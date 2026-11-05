package com.ghost.ghost_sovereign

import java.nio.ByteBuffer
import java.security.MessageDigest
import java.util.Arrays

object MemoryProtector {
    fun wipe(buffer: ByteBuffer) {
        buffer.position(0)
        buffer.put(ByteArray(buffer.capacity()))
        buffer.clear()
    }

    fun wipe(array: ByteArray) { Arrays.fill(array, 0.toByte()) }
    fun wipe(array: CharArray) { Arrays.fill(array, '\u0000') }

    fun constantTimeEquals(a: ByteArray, b: ByteArray): Boolean {
        return MessageDigest.isEqual(a, b)
    }
}
