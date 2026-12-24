<?php

use App\Enums\CategoryType;
use App\Enums\LabelSource;
use App\Enums\OAuthScope;
use App\Features\AiConnectorNotice;
use App\Models\Account;
use App\Models\Category;
use App\Models\Dashboard;
use App\Models\Label;
use App\Models\McpToolCall;
use App\Models\Transaction;
use App\Models\User;
use App\Services\ConnectedApps;
use App\Services\CurrencyConversionService;
use Illuminate\Support\Facades\Http;
use Laravel\Passport\Token;
use Laravel\Pennant\Feature;

/*
 * The system dashboard's notice for people who never used the AI Connector:
 * who gets it, the finding it opens with, dismissing it, and the status the
 * page polls while the user connects an assistant.
 */

beforeEach(function (): void {
    Http::fake();
    $this->travelTo('2026-12-24 12:00:00');
    $this->withoutVite();
});

/** Past the "Finish setting up" window, with an account and one old movement. */
function connectorNoticeUser(array $attributes = [], bool $flag = true): User
{
    $user = User::factory()->onboarded()->create([
        'currency_code' => 'EUR',
        'timezone' => 'Europe/Madrid',
        'onboarded_at' => now()->subYear(),
        ...$attributes,
    ]);
    Account::factory()->create(['user_id' => $user->id, 'currency_code' => $user->currency_code, 'type' => 'checking']);
    connectorNoticeSpend($user, null, ['2026-01-10' => 100]);

    if ($flag) {
        Feature::for($user)->activate(AiConnectorNotice::class);
    }

    return $user;
}

function connectorNoticeCategory(User $user, string $name, ?Category $parent = null): Category
{
    return Category::factory()->create([
        'user_id' => $user->id,
        'name' => $name,
        'type' => CategoryType::Expense,
        'parent_id' => $parent?->id,
    ]);
}

/**
 * @param  array<string, int>  $spending  minor units by date; negative is a refund
 */
function connectorNoticeSpend(User $user, ?Category $category, array $spending, array $attributes = []): void
{
    foreach ($spending as $date => $amount) {
        Transaction::factory()->create([
            'user_id' => $user->id,
            'account_id' => $user->accounts()->first()->id,
            'category_id' => $category?->id,
            'currency_code' => $user->currency_code,
            'amount' => -$amount,
            'transaction_date' => $date,
            ...$attributes,
        ]);
    }
}

/** @return array<string, mixed> */
function noticeProps(User $user, array $query = []): array
{
    return test()->actingAs($user)->get(route('dashboard', $query), [
        'X-Inertia' => 'true',
        'X-Inertia-Partial-Component' => 'dashboard',
        'X-Inertia-Partial-Data' => 'aiConnectorNotice',
    ])->assertOk()->json('props');
}

function connectorNoticeFor(User $user): ?array
{
    return noticeProps($user)['aiConnectorNotice'];
}

describe('who sees it', function (): void {
    it('sends no prop at all without the flag', function (): void {
        expect(noticeProps(connectorNoticeUser(flag: false)))->not->toHaveKey('aiConnectorNotice');
    });

    it('offers it, with the URL to paste, to a user who never connected an assistant', function (): void {
        expect(connectorNoticeFor(connectorNoticeUser()))->toBe(['oauth_url' => url('/mcp/oauth'), 'finding' => null]);
    });

    it('leaves out whoever has used or set up the connector', function (Closure $setUp): void {
        $user = connectorNoticeUser();
        $setUp($user);

        expect(connectorNoticeFor($user))->toBeNull();
    })->with([
        'a tool call' => [fn (User $user) => McpToolCall::factory()->create(['user_id' => $user->id])],
        'a connected app' => [fn (User $user) => issueOAuthToken($user)],
        'an app revoked since' => [function (User $user): void {
            $client = oauthClient();
            issueOAuthToken($user, ['mcp:use'], $client);
            app(ConnectedApps::class)->revoke($user, OAuthScope::Mcp, $client->id);
        }],
        'an app whose token expired' => [function (User $user): void {
            issueOAuthToken($user);
            Token::query()->where('user_id', $user->id)->update(['expires_at' => now()->subMonth()]);
        }],
        'a read token' => [fn (User $user) => $user->createToken('cli', ['mcp:read'])],
        'a wildcard token' => [fn (User $user) => $user->createToken('cli', ['*'])],
    ]);

    it('does not take an API connection or token for the connector', function (): void {
        $user = connectorNoticeUser();
        issueOAuthToken($user, ['api:use']);
        $user->createToken('script', ['api:read']);

        expect(connectorNoticeFor($user))->not->toBeNull();
    });

    it('never shows it on the shared accounts', function (string $account): void {
        config(["app.{$account}.email" => 'shared@whisper.money']);

        expect(connectorNoticeFor(connectorNoticeUser(['email' => 'shared@whisper.money'])))->toBeNull();
    })->with(['demo', 'press']);

    it('never shows it on a dashboard of the user\'s own', function (): void {
        $user = connectorNoticeUser();
        $dashboard = Dashboard::factory()->create(['user_id' => $user->id]);

        expect(noticeProps($user, ['dashboard' => $dashboard->id])['aiConnectorNotice'])->toBeNull();
    });

    it('waits while the setup checklist is on screen', function (): void {
        $user = connectorNoticeUser(['onboarded_at' => now()->subDay()]);

        expect(connectorNoticeFor($user))->toBeNull();

        $user->forceFill(['dashboard_setup_dismissed_at' => now()])->save();

        expect(connectorNoticeFor($user->fresh()))->not->toBeNull();
    });

    it('waits while the dashboard has no real movement yet', function (): void {
        $user = connectorNoticeUser();
        $user->transactions()->delete();
        $user->accounts()->update(['type' => 'investment']);

        expect(connectorNoticeFor($user))->toBeNull();
    });
});

describe('the finding', function (): void {
    it('tells the category that rose most against the same days of last month', function (): void {
        $user = connectorNoticeUser();
        $restaurants = connectorNoticeCategory($user, 'Restaurants');
        connectorNoticeSpend($user, $restaurants, [
            '2026-07-10' => 15800, '2026-08-10' => 17100, '2026-09-10' => 14900, '2026-10-10' => 18000,
            '2026-11-10' => 17300, '2026-11-28' => 2000, '2026-12-24' => 23700,
        ]);
        connectorNoticeSpend($user, connectorNoticeCategory($user, 'Transport'), ['2026-11-10' => 10000, '2026-12-10' => 13000]);

        expect(connectorNoticeFor($user)['finding'])->toBe([
            'category' => ['name' => 'Restaurants', 'color' => $restaurants->color],
            'currency_code' => 'EUR',
            'rise' => 6400,
            'months' => [
                ['month' => '2026-07', 'amount' => 15800],
                ['month' => '2026-08', 'amount' => 17100],
                ['month' => '2026-09', 'amount' => 14900],
                ['month' => '2026-10', 'amount' => 18000],
                ['month' => '2026-11', 'amount' => 19300],
                ['month' => '2026-12', 'amount' => 23700],
            ],
            'highest_since' => '2026-07',
        ]);
    });

    it('only tells a clear rise', function (int $before, int $now, ?int $rise): void {
        $user = connectorNoticeUser();
        connectorNoticeSpend($user, connectorNoticeCategory($user, 'Restaurants'), ['2026-11-10' => $before, '2026-12-10' => $now]);

        expect(connectorNoticeFor($user)['finding']['rise'] ?? null)->toBe($rise);
    })->with([
        'under 20 units more' => [1000, 2999, null],
        '20 units more' => [1000, 3000, 2000],
        'under 20 % more' => [100000, 119999, null],
        '20 % more' => [100000, 120000, 20000],
        'nothing to compare with' => [0, 50000, null],
    ]);

    it('needs the rise to matter next to everything spent', function (int $now, ?int $rise): void {
        $user = connectorNoticeUser();
        connectorNoticeSpend($user, connectorNoticeCategory($user, 'Restaurants'), ['2026-11-10' => 10000, '2026-12-10' => $now]);
        connectorNoticeSpend($user, connectorNoticeCategory($user, 'Rent'), ['2026-11-01' => 90000, '2026-12-01' => 90000]);

        expect(connectorNoticeFor($user)['finding']['rise'] ?? null)->toBe($rise);
    })->with([
        'under 3 %' => [12999, null],
        '3 %' => [13000, 3000],
    ]);

    it('reads the floors in the currency\'s own units', function (string $currency, int $before, int $now, ?int $rise): void {
        $user = connectorNoticeUser(['currency_code' => $currency]);
        connectorNoticeSpend($user, connectorNoticeCategory($user, 'Restaurants'), ['2026-11-10' => $before, '2026-12-10' => $now]);

        expect(connectorNoticeFor($user)['finding']['rise'] ?? null)->toBe($rise);
    })->with([
        'under 20 yen' => ['JPY', 30, 49, null],
        '20 yen' => ['JPY', 30, 50, 20],
        '20 dinars, in thousandths' => ['KWD', 30000, 49999, null],
    ]);

    it('picks the first by id when two rose the same', function (): void {
        $user = connectorNoticeUser();
        $categories = collect([connectorNoticeCategory($user, 'One'), connectorNoticeCategory($user, 'Two')]);
        $categories->each(fn (Category $category) => connectorNoticeSpend($user, $category, ['2026-11-10' => 10000, '2026-12-10' => 20000]));

        expect(connectorNoticeFor($user)['finding']['category']['name'])->toBe($categories->sortBy('id')->first()->name);
    });

    it('nets refunds, down to a negative month', function (): void {
        $user = connectorNoticeUser();
        connectorNoticeSpend($user, connectorNoticeCategory($user, 'Travel'), ['2026-11-10' => -50000, '2026-12-10' => 90000]);
        connectorNoticeSpend($user, connectorNoticeCategory($user, 'Restaurants'), ['2026-10-10' => -3000, '2026-11-10' => 10000, '2026-12-10' => 20000]);

        $finding = connectorNoticeFor($user)['finding'];

        expect($finding['category']['name'])->toBe('Restaurants')
            ->and($finding['months'][3]['amount'])->toBe(-3000);
    });

    it('says nothing in the first week of the month', function (string $today, bool $told): void {
        $user = connectorNoticeUser();
        connectorNoticeSpend($user, connectorNoticeCategory($user, 'Restaurants'), ['2026-11-01' => 10000, '2026-12-01' => 20000]);
        $this->travelTo($today);

        expect(connectorNoticeFor($user)['finding'] !== null)->toBe($told);
    })->with([
        'the 6th' => ['2026-12-06 12:00:00', false],
        'the 7th' => ['2026-12-07 12:00:00', true],
        'the 7th in Madrid, the 6th in UTC' => ['2026-12-06 23:30:00', true],
    ]);

    it('does not read a history that starts last month as a rise', function (): void {
        $user = connectorNoticeUser();
        $user->transactions()->delete();
        connectorNoticeSpend($user, connectorNoticeCategory($user, 'Restaurants'), ['2026-11-20' => 5000, '2026-12-10' => 20000]);

        expect(connectorNoticeFor($user))->not->toBeNull()
            ->and(connectorNoticeFor($user)['finding'])->toBeNull();
    });

    it('does not read a second account added last month as a rise', function (): void {
        $user = connectorNoticeUser();
        $restaurants = connectorNoticeCategory($user, 'Restaurants');
        connectorNoticeSpend($user, $restaurants, ['2026-11-10' => 10000]);
        $card = Account::factory()->create(['user_id' => $user->id, 'currency_code' => 'EUR', 'type' => 'credit_card']);
        connectorNoticeSpend($user, $restaurants, ['2026-11-20' => 1000, '2026-12-10' => 20000], ['account_id' => $card->id]);

        expect(connectorNoticeFor($user)['finding'])->toBeNull();
    });

    it('does not read categorizing more as spending more', function (int $uncategorized, ?int $rise): void {
        $user = connectorNoticeUser();
        connectorNoticeSpend($user, connectorNoticeCategory($user, 'Groceries'), ['2026-11-10' => 5000, '2026-12-10' => 40000]);
        connectorNoticeSpend($user, null, ['2026-11-11' => $uncategorized]);

        expect(connectorNoticeFor($user)['finding']['rise'] ?? null)->toBe($rise);
    })->with([
        'when it could explain the rise' => [35000, null],
        'when it could not' => [34999, 35000],
    ]);

    it('compares a 31st with the whole of a shorter month', function (): void {
        $this->travelTo('2026-12-31 12:00:00');
        $user = connectorNoticeUser();
        connectorNoticeSpend($user, connectorNoticeCategory($user, 'Restaurants'), ['2026-11-30' => 10000, '2026-12-31' => 15000]);

        $finding = connectorNoticeFor($user)['finding'];

        expect($finding['rise'])->toBe(5000)
            ->and($finding['months'][4]['amount'])->toBe(10000);
    });

    it('names the month the current one is the highest since', function (array $spending, ?string $since, array $uncategorized = []): void {
        $user = connectorNoticeUser();
        connectorNoticeSpend($user, null, $uncategorized);
        connectorNoticeSpend($user, connectorNoticeCategory($user, 'Restaurants'), [...$spending, '2026-11-10' => 10000, '2026-12-10' => 20000]);

        expect(connectorNoticeFor($user)['finding']['highest_since'])->toBe($since);
    })->with([
        'the latest higher month' => [['2026-07-10' => 40000, '2026-09-10' => 30000, '2026-10-10' => 5000], '2026-09'],
        'a month that ties' => [['2026-09-10' => 20000], '2026-09'],
        'the first month with spending when none is higher' => [['2026-09-10' => 5000], '2026-09'],
        'a month whose uncategorized spending could tie' => [['2026-08-10' => 5000, '2026-09-10' => 5000, '2026-10-10' => 5000], '2026-09', ['2026-09-11' => 15000]],
        'nothing when only last month has any' => [[], null],
        'nothing when last month was higher as a whole' => [['2026-11-28' => 30000], null],
    ]);

    it('follows the dashboard\'s own rules for the figures', function (): void {
        $this->mock(CurrencyConversionService::class)
            ->shouldReceive('getRatesForCurrency')->andReturn(['usd' => 2.0]);
        $user = connectorNoticeUser();
        $food = connectorNoticeCategory($user, 'Food');
        $restaurants = connectorNoticeCategory($user, 'Restaurants', $food);
        // Folded into the parent, in the user's currency, at the user's share.
        connectorNoticeSpend($user, $food, ['2026-11-10' => 5000, '2026-12-10' => 5000]);
        connectorNoticeSpend($user, $restaurants, ['2026-12-10' => 8000], ['currency_code' => 'USD']);
        connectorNoticeSpend($user, $restaurants, ['2026-12-11' => 6000], ['ownership_percentage' => 50]);
        // Netted, still to come, and not spending at all.
        connectorNoticeSpend($user, $restaurants, ['2026-12-12' => -1000, '2026-12-28' => 90000]);
        connectorNoticeSpend($user, $restaurants, ['2026-12-13' => 70000]);
        $user->transactions()->where('amount', -70000)->first()->labels()
            ->attach(Label::factory()->create(['user_id' => $user->id, 'source' => LabelSource::Estimate]));

        $finding = connectorNoticeFor($user)['finding'];

        expect($finding['category']['name'])->toBe('Food')
            ->and($finding['rise'])->toBe(6000)
            ->and($finding['months'][5]['amount'])->toBe(11000);
    });

    it('leaves out a deleted category', function (): void {
        $user = connectorNoticeUser();
        $category = connectorNoticeCategory($user, 'Restaurants');
        connectorNoticeSpend($user, $category, ['2026-11-10' => 10000, '2026-12-10' => 20000]);
        $category->delete();

        expect(connectorNoticeFor($user)['finding'])->toBeNull();
    });
});

describe('dismissing it', function (): void {
    it('puts it away for good', function (): void {
        $user = connectorNoticeUser();

        $this->actingAs($user)->post(route('dashboard.ai-connector.dismiss'))->assertNoContent();

        expect($user->fresh()->ai_connector_notice_dismissed_at)->not->toBeNull()
            ->and(connectorNoticeFor($user->fresh()))->toBeNull();
    });

    it('is closed to the demo account', function (): void {
        config(['app.demo.email' => 'demo@whisper.money']);
        $user = connectorNoticeUser(['email' => 'demo@whisper.money']);

        $this->actingAs($user)->post(route('dashboard.ai-connector.dismiss'));

        expect($user->fresh()->ai_connector_notice_dismissed_at)->toBeNull();
    });
});

describe('the connection status', function (): void {
    it('is not connected until an assistant is', function (): void {
        $user = connectorNoticeUser();
        issueOAuthToken($user, ['api:use']);
        issueOAuthToken(User::factory()->create());

        $this->actingAs($user)->getJson(route('dashboard.ai-connector.status'))
            ->assertExactJson(['connected' => false, 'app' => null]);
    });

    it('names a connected app only when it is verified', function (string $redirect, ?string $app): void {
        $user = connectorNoticeUser();
        issueOAuthToken($user, ['mcp:use'], oauthClient('Claude', $redirect));

        $this->actingAs($user)->getJson(route('dashboard.ai-connector.status'))
            ->assertExactJson(['connected' => true, 'app' => $app]);
    })->with([
        'verified' => [CLAUDE_CALLBACK, 'Claude'],
        'an app calling itself Claude' => ['http://localhost:8123/callback', null],
    ]);

    it('is connected by a personal token too, with no app to name', function (): void {
        $user = connectorNoticeUser();
        $user->createToken('cli', ['mcp:read']);

        $this->actingAs($user)->getJson(route('dashboard.ai-connector.status'))
            ->assertExactJson(['connected' => true, 'app' => null]);
    });

    it('asks for a session', function (): void {
        $this->getJson(route('dashboard.ai-connector.status'))->assertUnauthorized();
    });
});
