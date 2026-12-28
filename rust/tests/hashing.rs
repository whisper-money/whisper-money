use laravel::hash::{self, PasswordHash};

/// `password_hash('secret', PASSWORD_BCRYPT)` from PHP 8.5: the format every password in the PHP
/// app's `users` table has.
const STORED_HASH: &str = "$2y$12$rhi95Op/uZudPoHr6PE/i.Q5FIzHYy9w7KGA8jh8vUcryK7mo2Jyu";

#[laravel::test]
async fn a_stored_bcrypt_hash_verifies() {
    assert!(hash::check("secret", STORED_HASH).await);
    assert!(hash::check("secret", &PasswordHash::from(STORED_HASH)).await);
}

#[laravel::test]
async fn a_stored_bcrypt_hash_rejects_another_password() {
    assert!(!hash::check("not-the-secret", STORED_HASH).await);
}
