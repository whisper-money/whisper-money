<?php

namespace Tests\Support\Parity\Browser;

use GuzzleHttp\Cookie\CookieJar;
use GuzzleHttp\Cookie\SetCookie;

/**
 * Decides which cookies a browser request carries to the Rust server: the browser's own, plus the
 * session `actingAs()` started in the test's cookie jar (through `/_test/login-as`).
 *
 * The browser keeps the session Rust hands it, so its cookie wins once it has one. A jar cookie
 * fills in a cookie the browser lacks when it was never sent or the browser sends no cookie at all
 * (a fresh browser context, as each `visit()` opens), and replaces the browser's when the jar
 * changed since it was last sent (an `actingAs()` after the page was already open), as
 * `actingAs()` would in process. A cookie the browser dropped after it was sent (Rust expired it
 * on logout) stays dropped.
 */
final class BrowserCookies
{
    /**
     * The jar's value of each cookie when it was last sent, by name.
     *
     * @var array<string, string>
     */
    private array $sent = [];

    /**
     * Forgets what the previous test's jar sent.
     */
    public function reset(): void
    {
        $this->sent = [];
    }

    /**
     * @param  array<string, string>  $browser  The browser's cookies, by name, as it sent them.
     * @return array<string, string>
     */
    public function merge(array $browser, CookieJar $jar): array
    {
        $cookies = $browser;
        $freshContext = $browser === [];

        foreach ($jar->toArray() as $cookie) {
            $setCookie = new SetCookie($cookie);

            if ($setCookie->isExpired() || $setCookie->getValue() === null) {
                continue;
            }

            $name = $setCookie->getName();
            $value = $setCookie->getValue();

            $changed = ($this->sent[$name] ?? null) !== $value;

            if ($changed || ($freshContext && ! array_key_exists($name, $cookies))) {
                $cookies[$name] = $value;
            }

            $this->sent[$name] = $value;
        }

        return $cookies;
    }

    /**
     * The `Cookie` header that sends the cookies.
     *
     * @param  array<string, string>  $cookies
     */
    public static function header(array $cookies): string
    {
        return implode('; ', array_map(
            fn (string $name, string $value): string => "{$name}={$value}",
            array_keys($cookies),
            $cookies,
        ));
    }

    /**
     * The cookies of a `Cookie` header, by name, their values as sent.
     *
     * @return array<string, string>
     */
    public static function parse(string $header): array
    {
        $cookies = [];

        foreach (explode(';', $header) as $pair) {
            [$name, $value] = array_pad(explode('=', trim($pair), 2), 2, '');

            if ($name !== '') {
                $cookies[$name] = $value;
            }
        }

        return $cookies;
    }
}
