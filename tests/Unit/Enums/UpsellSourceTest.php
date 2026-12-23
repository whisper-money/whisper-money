<?php

use App\Enums\UpsellSource;

it('sends a checkout started outside the wizard nowhere special and asks for no AI consent', function (UpsellSource $source) {
    expect($source->onboardingReturn())->toBeNull()
        ->and($source->grantsAiConsent())->toBeFalse();
})->with([
    'paywall' => [UpsellSource::Paywall],
    'billing settings' => [UpsellSource::Billing],
    'API settings' => [UpsellSource::Api],
    'MCP settings' => [UpsellSource::Mcp],
    'forecast' => [UpsellSource::Forecast],
    'custom dashboards' => [UpsellSource::CustomDashboard],
]);

it('switches the AI consent on from the in-app dialogs that disclose it, without a way back into the wizard', function (UpsellSource $source) {
    expect($source->grantsAiConsent())->toBeTrue()
        ->and($source->onboardingReturn())->toBeNull();
})->with([
    'AI categorization dialog' => [UpsellSource::AiCategorization],
    'second offer' => [UpsellSource::SecondOffer],
]);

it('maps the paywall, billing, API and MCP points to their query values', function () {
    expect(UpsellSource::tryFrom('paywall'))->toBe(UpsellSource::Paywall)
        ->and(UpsellSource::tryFrom('billing'))->toBe(UpsellSource::Billing)
        ->and(UpsellSource::tryFrom('api'))->toBe(UpsellSource::Api)
        ->and(UpsellSource::tryFrom('mcp'))->toBe(UpsellSource::Mcp)
        ->and(UpsellSource::tryFrom('forecast'))->toBe(UpsellSource::Forecast)
        ->and(UpsellSource::tryFrom('custom_dashboard'))->toBe(UpsellSource::CustomDashboard);
});

it('credits the paywall to the prompt that sent the user there, and only to one allowed to', function (mixed $origin, UpsellSource $source) {
    expect(UpsellSource::forPaywall($origin))->toBe($source);
})->with([
    'no origin' => [null, UpsellSource::Paywall],
    'the paywall itself' => ['paywall', UpsellSource::Paywall],
    'the custom dashboards prompt' => ['custom_dashboard', UpsellSource::CustomDashboard],
    'a point with its own checkout' => ['second_offer', UpsellSource::Paywall],
    'an onboarding gate' => ['onboarding_bank', UpsellSource::Paywall],
    'an unknown value' => ['bogus', UpsellSource::Paywall],
    'a non-string value' => [['custom_dashboard'], UpsellSource::Paywall],
]);
