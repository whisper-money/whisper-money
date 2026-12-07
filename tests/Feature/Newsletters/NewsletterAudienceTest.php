<?php

use App\Models\SuppressedEmailAddress;
use App\Models\User;
use App\Models\UserSetting;
use App\Services\Newsletter\NewsletterAudience;

function audienceIds(): array
{
    return app(NewsletterAudience::class)->query()->pluck('users.id')->sort()->values()->all();
}

it('includes users who keep marketing on, with or without a settings row', function (): void {
    $withoutSettings = User::factory()->create();
    $optedIn = User::factory()->create();
    UserSetting::factory()->for($optedIn)->create(['notify_marketing' => true]);

    expect(audienceIds())->toEqualCanonicalizing([$withoutSettings->id, $optedIn->id]);
});

it('leaves out users who switched marketing off', function (): void {
    $optedOut = User::factory()->create();
    UserSetting::factory()->for($optedOut)->create(['notify_marketing' => false]);

    expect(audienceIds())->toBe([]);
});

it('leaves out suppressed addresses whatever their case', function (): void {
    User::factory()->create(['email' => 'Bounced@Example.com']);
    SuppressedEmailAddress::factory()->create(['email' => 'bounced@example.com']);

    expect(audienceIds())->toBe([]);
});

it('leaves out deleted users', function (): void {
    User::factory()->create()->delete();

    expect(audienceIds())->toBe([]);
});

it('leaves out the demo, press and reviewer accounts', function (): void {
    User::factory()->create(['email' => config('app.demo.email')]);
    User::factory()->create(['email' => config('app.press.email')]);
    User::factory()->create(['email' => config('app.review.email')]);
    $reader = User::factory()->create();

    expect(audienceIds())->toBe([$reader->id]);
});

it('counts the audience per language version', function (): void {
    User::factory()->count(2)->create(['locale' => 'es']);
    User::factory()->create(['locale' => 'en']);
    User::factory()->create(['locale' => 'fr']);
    User::factory()->create(['locale' => null]);
    $optedOut = User::factory()->create(['locale' => 'es']);
    UserSetting::factory()->for($optedOut)->create(['notify_marketing' => false]);

    expect(app(NewsletterAudience::class)->countByLocale())->toBe(['es' => 2, 'en' => 3]);
});
