package com.ghost.ghost_sovereign

import java.security.GeneralSecurityException
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class RustBridgeDatabaseKeyPolicyTest {
    @Test
    fun permitsExistingMasterKeyForDecryption() {
        GhostSecurityManager.requireExistingMasterKey(aliasExists = true)
    }

    @Test(expected = GeneralSecurityException::class)
    fun refusesToGenerateReplacementWhenMasterKeyAliasIsMissing() {
        GhostSecurityManager.requireExistingMasterKey(aliasExists = false)
    }

    @Test
    fun createsKeyOnlyForFreshInstall() {
        assertTrue(
            shouldCreateNewDatabaseKey(
                hasStoredIv = false,
                hasStoredCiphertext = false,
                hasExistingDatabaseArtifacts = false,
            ),
        )
    }

    @Test
    fun reusesCompleteWrappedKeyRecord() {
        assertFalse(
            shouldCreateNewDatabaseKey(
                hasStoredIv = true,
                hasStoredCiphertext = true,
                hasExistingDatabaseArtifacts = true,
            ),
        )
    }

    @Test(expected = GeneralSecurityException::class)
    fun rejectsPartialWrappedKeyRecord() {
        shouldCreateNewDatabaseKey(
            hasStoredIv = true,
            hasStoredCiphertext = false,
            hasExistingDatabaseArtifacts = false,
        )
    }

    @Test(expected = GeneralSecurityException::class)
    fun refusesToReplaceKeyWhenDatabaseFilesExist() {
        shouldCreateNewDatabaseKey(
            hasStoredIv = false,
            hasStoredCiphertext = false,
            hasExistingDatabaseArtifacts = true,
        )
    }
}
