<?php

declare(strict_types=1);

namespace Tests\Support;

use Illuminate\Http\Client\Request;
use Illuminate\Support\Facades\Http;

/**
 * Enable Banking's API answered over HTTP, for the browser tests: the app's own provider runs
 * against it, PHP's or Rust's, so the full UI → authorize → callback → mapping → sync flow works
 * in CI without the live sandbox.
 *
 * The bank's login is {@see BANK_PAGE}, a page of ours that loads without a network. A test that
 * leaves for the bank comes back with {@see comeBackFrom()}, as the bank's redirect would.
 */
final class FakeEnableBanking
{
    /**
     * Where the authorization sends the user, in place of the bank. Relative, because the provider
     * turns an `http://` URL into an `https://` one, which the test server doesn't speak.
     */
    public const string BANK_PAGE = '/privacy';

    /**
     * Turns open banking on with a throwaway key, for the app's own provider to sign with.
     */
    public static function configure(): void
    {
        config([
            'services.enablebanking.enabled' => true,
            'services.enablebanking.app_id' => 'test-app-id',
            // The app reads the key under its base path.
            'services.enablebanking.private_key_path' => str_repeat('../', substr_count(base_path(), '/')).ltrim(enableBankingTestKey(), '/'),
        ]);
    }

    /**
     * Turns open banking on and stubs every endpoint the app calls.
     */
    public static function fake(): void
    {
        self::configure();

        $validUntil = now()->addDays(90)->toIso8601String();

        Http::fake([
            'api.enablebanking.com/aspsps*' => Http::response(['aspsps' => [
                // One of the beta connectors (`banking.beta_banks`), so the badge and
                // the confirm-step notice are exercised by the browser flow.
                ['name' => 'MyInvestor Banco', 'country' => 'ES', 'logo' => null, 'maximum_consent_validity' => 7776000],
                ['name' => 'BBVA', 'country' => 'ES', 'logo' => null, 'maximum_consent_validity' => 7776000],
            ]]),
            'api.enablebanking.com/auth' => Http::response(['url' => self::BANK_PAGE, 'authorization_id' => 'fake-auth']),
            // New account ids on the same IBANs, as a reconnect gets them.
            'api.enablebanking.com/sessions' => Http::response([
                'session_id' => 'fake-session',
                'aspsp' => ['name' => 'MyInvestor Banco', 'country' => 'ES'],
                'accounts' => [
                    ['uid' => 'fake-uid-0', 'currency' => 'EUR', 'name' => 'MyInvestor Banco account 1', 'account_id' => ['iban' => 'ES1800810602610001111120']],
                    ['uid' => 'fake-uid-1', 'currency' => 'EUR', 'name' => 'MyInvestor Banco account 2', 'account_id' => ['iban' => 'ES6200810602620003333338']],
                ],
                'access' => ['valid_until' => $validUntil],
            ]),
            // The accounts an existing connection still offers, linked or not.
            'api.enablebanking.com/sessions/*' => Http::response([
                'status' => 'AUTHORIZED',
                'accounts' => [['uid' => 'ext-manage-1'], ['uid' => 'ext-manage-2']],
                'access' => ['valid_until' => $validUntil],
            ]),
            'api.enablebanking.com/accounts/ext-manage-2/details' => Http::response([
                'uid' => 'ext-manage-2',
                'account_id' => ['iban' => 'ES6200810602620003333338'],
                'currency' => 'EUR',
                'name' => 'Sabadell Savings',
            ]),
            'api.enablebanking.com/accounts/*/transactions*' => Http::response(['transactions' => [], 'continuation_key' => null]),
            'api.enablebanking.com/accounts/*/balances' => Http::response(['balances' => []]),
            // Nothing may reach the real API: PHP would send what no stub matches.
            'api.enablebanking.com/*' => Http::response([], 404),
        ]);
    }

    /**
     * The redirect the bank ends on once the user has logged in there, with the state the app sent
     * it: the connection is only found when that is the one it stored.
     */
    public static function comeBackFrom(mixed $page): mixed
    {
        [$authorization] = Http::recorded(fn (Request $request): bool => str_ends_with($request->url(), 'api.enablebanking.com/auth'))->last();

        return $page->navigate('/open-banking/callback?code=fake&state='.$authorization['state']);
    }
}
