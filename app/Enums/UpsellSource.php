<?php

namespace App\Enums;

/**
 * The upsell entry point a subscription checkout was started from, used to
 * attribute revenue to each upgrade prompt. The value is carried into Stripe as
 * subscription metadata and persisted onto the local subscription so revenue
 * can be measured per upsell point.
 *
 * Mirrored on the frontend by two unions, each covering the points its own
 * screens use: UpsellSource in components/subscription/upgrade-dialog.tsx for
 * the in-app dialog, and OfferSource in components/subscription/
 * subscription-offer.tsx for the onboarding gates and the paywall (including
 * the points that send the user to the paywall, see forPaywall()). The billing
 * settings page passes its point to checkoutHref() directly. Keep the matching
 * one in sync when adding a point (an unknown value is silently dropped by
 * tryFrom()).
 */
enum UpsellSource: string
{
    case AiCategorization = 'ai_categorization';
    case Connections = 'connections';
    case Accounts = 'accounts';
    case OnboardingBank = 'onboarding_bank';
    case OnboardingBroker = 'onboarding_broker';
    case OnboardingAi = 'onboarding_ai';
    case SecondOffer = 'second_offer';
    case Paywall = 'paywall';
    case Billing = 'billing';
    case Api = 'api';
    case Mcp = 'mcp';
    case Forecast = 'forecast';
    case CustomDashboard = 'custom_dashboard';

    /**
     * The point a checkout started on the paywall is attributed to. A prompt
     * elsewhere in the app that links to the paywall (`/subscribe?source=…`)
     * passes its own point along, so the subscription is credited to the
     * prompt that sold it rather than to the screen it was bought on. Only the
     * points listed here may do that; anything else, or nothing, is the
     * paywall itself — including a non-string query value such as `source[]=`.
     */
    public static function forPaywall(mixed $origin): self
    {
        return match (is_string($origin) ? self::tryFrom($origin) : null) {
            self::CustomDashboard => self::CustomDashboard,
            default => self::Paywall,
        };
    }

    /**
     * Where a checkout started from this point sends the user once the plan is
     * active, as query parameters for the onboarding route. The three gates
     * interrupt a flow the user is in the middle of, so they go back to the step
     * that sent them — with the picker they reached for reopened, since paying
     * for that connection was the whole point of the detour. A broker gate that
     * came back to the bank picker would drop the user in front of a country
     * list they never asked for. Every other point is reached from the app
     * itself and has somewhere of its own to return to.
     *
     * @return array<string, string>|null
     */
    public function onboardingReturn(): ?array
    {
        return match ($this) {
            self::OnboardingBank => ['step' => 'create-account', 'connect' => 'bank'],
            self::OnboardingBroker => ['step' => 'create-account', 'connect' => 'broker'],
            self::OnboardingAi => ['step' => 'ai-suggestions'],
            default => null,
        };
    }

    /**
     * Whether the screen behind this point discloses, in a row the user cannot
     * miss, what the AI sorting sends out — and so is allowed to switch the
     * consent on with the plan instead of asking for it again a step later. The
     * onboarding gates, the in-app AI categorization dialog and the second offer
     * (which promises to file the user's backlog) carry that row; every other
     * checkout leaves the consent to the screen that asks for it on its own
     * terms.
     */
    public function grantsAiConsent(): bool
    {
        return match ($this) {
            self::OnboardingBank, self::OnboardingBroker, self::OnboardingAi, self::AiCategorization, self::SecondOffer => true,
            default => false,
        };
    }
}
