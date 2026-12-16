package com.zenden.receiver

import android.content.Context
import android.net.ConnectivityManager
import android.net.NetworkCapabilities
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import java.net.Inet4Address
import java.net.InetSocketAddress
import java.net.ServerSocket
import java.net.Socket
import java.security.KeyPairGenerator
import java.security.KeyStore
import java.security.MessageDigest
import java.security.Principal
import java.security.PrivateKey
import java.security.cert.X509Certificate
import javax.net.ssl.SSLContext
import javax.net.ssl.SSLServerSocket
import javax.net.ssl.X509ExtendedKeyManager
import javax.security.auth.x500.X500Principal

internal class WifiPairing private constructor(
    private val address: Inet4Address,
    val key: ByteArray,
    val code: String,
    private val tls: SSLContext,
) {
    private val deadline = android.os.SystemClock.elapsedRealtime() + 120_000
    fun expired() = android.os.SystemClock.elapsedRealtime() >= deadline

    fun listener(): ServerSocket = (tls.serverSocketFactory.createServerSocket() as SSLServerSocket).apply {
        try {
            enabledProtocols = supportedProtocols.filter { it == "TLSv1.2" || it == "TLSv1.3" }.toTypedArray()
            soTimeout = 250
            bind(InetSocketAddress(address, 7802), 2)
        } catch (error: Exception) {
            close()
            throw error
        }
    }

    companion object {
        private const val ALIAS = "zenden-local-wifi"
        @Synchronized
        fun prepare(context: Context): WifiPairing {
            val manager = context.getSystemService(ConnectivityManager::class.java)
            @Suppress("DEPRECATION")
            val address = manager.allNetworks.asSequence()
                .filter { manager.getNetworkCapabilities(it)?.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) == true }
                .flatMap { manager.getLinkProperties(it)?.linkAddresses.orEmpty().asSequence() }
                .mapNotNull { it.address as? Inet4Address }
                .firstOrNull { it.isSiteLocalAddress || it.isLinkLocalAddress }
                ?: throw java.io.IOException("Conéctate a una red Wi-Fi con IPv4 local.")
            val store = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
            if (!store.containsAlias(ALIAS)) {
                KeyPairGenerator.getInstance(KeyProperties.KEY_ALGORITHM_EC, "AndroidKeyStore").apply {
                    initialize(KeyGenParameterSpec.Builder(ALIAS, KeyProperties.PURPOSE_SIGN)
                        .setAlgorithmParameterSpec(java.security.spec.ECGenParameterSpec("secp256r1"))
                        .setDigests(KeyProperties.DIGEST_SHA256, KeyProperties.DIGEST_SHA384, KeyProperties.DIGEST_SHA512)
                        .setCertificateSubject(X500Principal("CN=Zenden Wi-Fi"))
                        .build())
                    generateKeyPair()
                }
            }
            val certificate = store.getCertificate(ALIAS) as X509Certificate
            val privateKey = store.getKey(ALIAS, null) as PrivateKey
            val identity = object : X509ExtendedKeyManager() {
                override fun getServerAliases(type: String?, issuers: Array<out Principal>?) =
                    if (type == "EC") arrayOf(ALIAS) else null
                override fun chooseServerAlias(type: String?, issuers: Array<out Principal>?, socket: Socket?) =
                    getServerAliases(type, issuers)?.firstOrNull()
                override fun getCertificateChain(alias: String?) =
                    if (alias == ALIAS) arrayOf(certificate) else null
                override fun getPrivateKey(alias: String?) = if (alias == ALIAS) privateKey else null
                override fun getClientAliases(type: String?, issuers: Array<out Principal>?): Array<String>? = null
                override fun chooseClientAlias(types: Array<out String>?, issuers: Array<out Principal>?, socket: Socket?): String? = null
            }
            val tls = SSLContext.getInstance("TLS").apply { init(arrayOf(identity), null, null) }
            val pin = MessageDigest.getInstance("SHA-256").digest(certificate.encoded)
            val key = AndroidUsbProtocol.newKey()
            fun hex(bytes: ByteArray) = bytes.joinToString("") { "%02x".format(it.toInt() and 0xff) }
            val code = listOf("zenden1", address.hostAddress, hex(pin), hex(key)).joinToString("/")
            return WifiPairing(address, key, code, tls)
        }
    }
}
