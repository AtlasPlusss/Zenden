package com.zenden.receiver

import android.content.Context
import android.net.ConnectivityManager
import android.net.NetworkCapabilities
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import java.io.DataInputStream
import java.io.IOException
import java.io.OutputStream
import java.net.DatagramPacket
import java.net.DatagramSocket
import java.net.SocketTimeoutException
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
    private val pin: ByteArray,
    private val tls: SSLContext,
) {
    private var deadline = android.os.SystemClock.elapsedRealtime() + IDLE_TIMEOUT_MS

    fun restartIdleTimeout() {
        deadline = android.os.SystemClock.elapsedRealtime() + IDLE_TIMEOUT_MS
    }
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

    @Volatile var confirm: ((String, (Boolean) -> Unit) -> Unit)? = null
    @Volatile private var discovery: DatagramSocket? = null
    private var approved = false

    fun startDiscovery() {
        val socket = DatagramSocket(null)
        try {
            socket.soTimeout = 250
            socket.bind(InetSocketAddress(7803))
        } catch (error: IOException) {
            socket.close()
            throw error
        }
        discovery = socket
        Thread({
            socket.use {
                val buffer = ByteArray(64)
                val model = android.os.Build.MODEL.take(28).encodeToByteArray()
                val response = ByteArray(12 + model.size)
                "ZDO1".encodeToByteArray().copyInto(response)
                model.copyInto(response, 12)
                while (!socket.isClosed && !expired()) {
                    val probe = DatagramPacket(buffer, buffer.size)
                    try {
                        socket.receive(probe)
                        val peer = probe.address as? Inet4Address ?: continue
                        if ((!peer.isSiteLocalAddress && !peer.isLinkLocalAddress) ||
                            probe.length != 12 || !buffer.copyOf(4).contentEquals("ZDD1".encodeToByteArray())) continue
                        buffer.copyInto(response, 4, 4, 12)
                        socket.send(DatagramPacket(response, response.size, peer, probe.port))
                    } catch (_: SocketTimeoutException) {
                        continue
                    } catch (_: IOException) {
                        break
                    }
                }
            }
        }, "zenden-wifi-discovery").start()
    }

    fun closeDiscovery() {
        discovery?.close()
        discovery = null
        confirm = null
    }

    // Inspect the request on the same TLS stream used to return the credential.
    // Existing video handshakes remain distinct and require the approved key.
    fun handleApproval(input: DataInputStream, output: OutputStream): Boolean {
        input.mark(4)
        val header = input.readInt()
        if (header != 0x5a505731) {
            input.reset()
            if (!approved) throw IOException("Wi-Fi pairing has not been approved")
            return false
        }
        val nonce = ByteArray(32)
        input.readFully(nonce)
        if (approved || expired()) {
            output.write(0)
            output.flush()
            return true
        }
        val digest = MessageDigest.getInstance("SHA-256").apply {
            update("Zenden Wi-Fi approval v1".encodeToByteArray())
            update(pin)
        }.digest(nonce)
        val code = digest.take(8).chunked(2).joinToString(" ") { pair ->
            pair.joinToString("") { "%02X".format(it.toInt() and 0xff) }
        }
        val answer = java.util.concurrent.ArrayBlockingQueue<Boolean>(1)
        confirm?.invoke(code) { accepted -> answer.offer(accepted) } ?: answer.offer(false)
        val accepted = try {
            answer.poll(30, java.util.concurrent.TimeUnit.SECONDS) == true && !expired()
        } catch (_: InterruptedException) {
            Thread.currentThread().interrupt()
            false
        }
        output.write(if (accepted) 1 else 0)
        if (accepted) output.write(key)
        output.flush()
        if (accepted) {
            approved = true
            restartIdleTimeout()
            discovery?.close()
        }
        return true
    }

    companion object {
        private const val IDLE_TIMEOUT_MS = 120_000L
        // Keystore authorizations are immutable. Existing installations need a new alias.
        private const val ALIAS = "zenden-local-wifi-tls-v2"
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
                        // Conscrypt hashes the TLS transcript before calling NONEwithECDSA.
                        // SHA-256 also allows Keystore to self-sign the identity certificate.
                        .setDigests(KeyProperties.DIGEST_NONE, KeyProperties.DIGEST_SHA256)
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
            return WifiPairing(address, key, pin, tls)
        }
    }
}
