use super::crypto::SPKI_ED25519_PREFIX;
use super::*;
use std::path::PathBuf;

#[test]
#[ignore = "requires an explicitly selected OpenSSL 3 executable"]
fn openssl_verifies_rfc8032_ed25519_vector_two_and_rejects_a_changed_message() {
    let openssl = PathBuf::from(env::var_os("BNIX_TEST_OPENSSL").expect("set BNIX_TEST_OPENSSL"));
    assert!(openssl.is_absolute());

    // RFC 8032 section 7.1, test 2. The vector uses public bytes only.
    let public = hex(&OsString::from(
        "3d4017c3e843895a92b70aa74d1b7ebc9c982ccf2ec4968cc0cd55f12af4660c",
    ))
    .unwrap();
    let mut der = [0; PUBLIC_KEY_BYTES];
    der[..SPKI_ED25519_PREFIX.len()].copy_from_slice(SPKI_ED25519_PREFIX);
    der[SPKI_ED25519_PREFIX.len()..].copy_from_slice(&public);
    let mut signature = [0; 64];
    signature[..32].copy_from_slice(
        &hex(&OsString::from(
            "92a009a9f0d4cab8720e820b5f642540a2b27b5416503f8fb3762223ebdb69da",
        ))
        .unwrap(),
    );
    signature[32..].copy_from_slice(
        &hex(&OsString::from(
            "085ac1e43e15996e458f3613d0f11d8c387b2eaeb4302aeeb00d291612bb0c00",
        ))
        .unwrap(),
    );

    let scratch = Scratch::new(&env::temp_dir()).unwrap();
    verify_ed25519(&openssl, &scratch, &der, b"\x72", &signature).unwrap();
    let scratch = Scratch::new(&env::temp_dir()).unwrap();
    assert!(verify_ed25519(&openssl, &scratch, &der, b"\x73", &signature).is_err());
    der[8] ^= 1;
    let scratch = Scratch::new(&env::temp_dir()).unwrap();
    assert!(verify_ed25519(&openssl, &scratch, &der, b"\x72", &signature).is_err());
}
