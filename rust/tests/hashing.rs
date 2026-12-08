use laravel::hash::{self, PasswordHash};

/// `password_hash('secret', PASSWORD_BCRYPT)` from PHP 8.5: the format every password in the PHP
/// app's `users` table has.
const PHP_HASH: &str = "$2y$12$rhi95Op/uZudPoHr6PE/i.Q5FIzHYy9w7KGA8jh8vUcryK7mo2Jyu";

#[laravel::test]
async fn a_bcrypt_hash_made_by_php_verifies() {
    assert!(hash::check("secret", PHP_HASH).await);
    assert!(hash::check("secret", &PasswordHash::from(PHP_HASH)).await);
}

#[laravel::test]
async fn a_bcrypt_hash_made_by_php_rejects_another_password() {
    assert!(!hash::check("not-the-secret", PHP_HASH).await);
}
