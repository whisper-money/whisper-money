<?php

namespace Tests\Support\Parity;

use DateTimeImmutable;
use Illuminate\Contracts\Auth\Authenticatable;
use Illuminate\Support\Facades\Auth;
use Laravel\Passport\AccessToken as ActingToken;
use Laravel\Passport\Bridge\AccessToken;
use Laravel\Passport\Bridge\Client;
use Laravel\Passport\Bridge\Scope;
use Laravel\Passport\ClientRepository;
use Laravel\Passport\Passport;
use League\OAuth2\Server\CryptKey;

/**
 * `Passport::actingAs()` logs in on PHP's `api` guard with no token at all, which Rust can't see:
 * this issues the access token it stands for, row and signed JWT, for the driver to send. Passport
 * dates a JWT with the real clock, so Rust refuses it in a test that travels away from now.
 */
final class PassportBearer
{
    private ?ActingToken $issuedFor = null;

    private ?string $jwt = null;

    /**
     * The `Authorization` header of the user `Passport::actingAs()` logged in, if it did.
     */
    public function header(): ?string
    {
        if (Auth::getDefaultDriver() !== 'api' || ! Auth::guard('api')->hasUser()) {
            return null;
        }

        $user = Auth::guard('api')->user();
        $token = $user->currentAccessToken();

        if (! $token instanceof ActingToken) {
            return null;
        }

        if ($token !== $this->issuedFor) {
            $this->jwt = $this->issue($user, $token);
            $this->issuedFor = $token;
        }

        return "Bearer {$this->jwt}";
    }

    private function issue(Authenticatable $user, ActingToken $acting): string
    {
        $userId = (string) $user->getAuthIdentifier();
        $clientId = $acting->oauth_client_id
            ?? app(ClientRepository::class)->createPersonalAccessGrantClient('Acting client', 'users')->getKey();
        $scopes = $acting->oauth_scopes;
        $expiresAt = new DateTimeImmutable('+1 hour');

        $token = new AccessToken($userId, array_map(fn (string $scope): Scope => new Scope($scope), $scopes), new Client($clientId));
        $token->setIdentifier(bin2hex(random_bytes(40)));
        $token->setExpiryDateTime($expiresAt);
        $token->setPrivateKey(new CryptKey(
            str_replace('\\n', "\n", (string) config('passport.private_key')) ?: 'file://'.Passport::keyPath('oauth-private.key'),
            keyPermissionsCheck: false,
        ));

        Passport::token()->forceFill([
            'id' => $token->getIdentifier(),
            'user_id' => $userId,
            'client_id' => $clientId,
            'scopes' => $scopes,
            'revoked' => false,
            'expires_at' => $expiresAt,
        ])->save();

        return $token->toString();
    }
}
