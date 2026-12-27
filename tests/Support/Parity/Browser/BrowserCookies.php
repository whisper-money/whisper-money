<?php

namespace Tests\Support\Parity\Browser;

use GuzzleHttp\Cookie\CookieJar;
use GuzzleHttp\Cookie\SetCookie;
use Psr\Http\Message\ResponseInterface;

/**
 * Decides which cookies a browser request carries to the Rust server: the browser's own, plus the
 * session `actingAs()` started in the test's cookie jar (through `/_test/login-as`).
 *
 * The browser keeps the session Rust hands it, so its cookie wins once it has one. A jar cookie
 * fills in a cookie the browser lacks when it was never sent or the browser sends no cookie at all
 * (a fresh browser context, as each `visit()` opens), and replaces the browser's when the jar
 * changed since it was last sent (an `actingAs()` after the page was already open), as
 * `actingAs()` would in process. A cookie the browser dropped after it was sent (Rust expired it
 * on logout) stays dropped, and one the test took out of the jar after it was sent (it logged out in
 * process) is taken from the browser too.
 *
 * The jar follows the session Rust hands the browser ({@see self::follow()}), so a login made in
 * the page carries over to the next `visit()`, as in process, where one session store and guard
 * serve every browser context.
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
     * Every value of each cookie the jar had, by name: all of them are the same login.
     *
     * @var array<string, array<string, true>>
     */
    private array $issued = [];

    /**
     * The values the test logged out of. An open page may go on sending one until an answer
     * replaces it.
     *
     * @var array<string, array<string, true>>
     */
    private array $revoked = [];

    /**
     * Forgets what the previous test's jar sent.
     */
    public function reset(): void
    {
        $this->sent = $this->issued = $this->revoked = [];
    }

    /**
     * @param  array<string, string>  $browser  The browser's cookies, by name, as it sent them.
     * @return array<string, string>
     */
    public function merge(array $browser, CookieJar $jar): array
    {
        $cookies = $browser;
        $freshContext = $browser === [];

        foreach (array_keys($this->sent) as $name) {
            if ($jar->getCookieByName($name) === null) {
                $this->revoked[$name] = [...$this->revoked[$name] ?? [], ...$this->issued[$name], $browser[$name] ?? '' => true];
                unset($this->sent[$name], $this->issued[$name]);
            }
        }

        $cookies = array_filter($cookies, fn (string $value, string $name): bool => ! isset($this->revoked[$name][$value]), ARRAY_FILTER_USE_BOTH);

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

            $this->remember($name, $value);
        }

        return $cookies;
    }

    /**
     * Keeps in the jar the cookie `$name` Rust's answer hands the browser, which already has it.
     *
     * @return bool whether the answer set it
     */
    public function follow(ResponseInterface $response, CookieJar $jar, string $name, string $domain): bool
    {
        foreach ($response->getHeader('Set-Cookie') as $header) {
            $cookie = SetCookie::fromString($header);

            if ($cookie->getName() === $name) {
                $cookie->setDomain($domain);
                $jar->setCookie($cookie);
                $this->remember($name, (string) $cookie->getValue());

                return true;
            }
        }

        return false;
    }

    private function remember(string $name, string $value): void
    {
        $this->sent[$name] = $value;
        $this->issued[$name][$value] = true;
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
