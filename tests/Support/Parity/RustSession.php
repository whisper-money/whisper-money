<?php

namespace Tests\Support\Parity;

use Illuminate\Contracts\Encryption\DecryptException;
use Illuminate\Contracts\Encryption\Encrypter;
use Illuminate\Cookie\CookieValuePrefix;
use Illuminate\Support\Arr;
use Illuminate\Support\MessageBag;
use Illuminate\Support\ViewErrorBag;

/**
 * Reads the session the Rust server keeps in its cookie (`SESSION_DRIVER=cookie`), so the
 * session assertions (`assertSessionHas`, `assertSessionHasErrors`…) that read the PHP session
 * store can see it.
 *
 * Rust encrypts cookies the way Laravel does (same cipher, same `<hmac of the name>|` prefix) and
 * the driver starts it with the PHP app's key, so the PHP encrypter opens it. The cookie holds
 * `{"id", "data", "expires"}`; flashed validation errors are `{"<form>": {"<field>": [...]}}`.
 */
final class RustSession
{
    /**
     * The session's attributes, or none when the cookie can't be opened.
     *
     * @return array<string, mixed>
     */
    public static function attributes(string $cookieValue, string $cookieName, Encrypter $encrypter): array
    {
        try {
            $decrypted = $encrypter->decryptString(rawurldecode($cookieValue));
        } catch (DecryptException) {
            return [];
        }

        $payload = json_decode(
            (string) CookieValuePrefix::validate($cookieName, $decrypted, $encrypter->getAllKeys()),
            true,
        );

        $attributes = is_array($payload) && is_array($payload['data'] ?? null) ? $payload['data'] : [];

        if (is_array($attributes['errors'] ?? null)) {
            $attributes['errors'] = self::errors($attributes['errors']);
        }

        return $attributes;
    }

    /**
     * The ID of the user the session guard logged in (`_auth.web`), or null for a guest.
     *
     * @param  array<string, mixed>  $attributes
     */
    public static function userId(array $attributes): ?string
    {
        $id = Arr::get($attributes, '_auth.web.id') ?? ($attributes['_auth.web']['id'] ?? null);

        return is_scalar($id) ? (string) $id : null;
    }

    /**
     * @param  array<string, array<string, list<string>>>  $forms
     */
    private static function errors(array $forms): ViewErrorBag
    {
        $bag = new ViewErrorBag;

        foreach ($forms as $form => $messages) {
            $bag->put($form, new MessageBag($messages));
        }

        return $bag;
    }
}
