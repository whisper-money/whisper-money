<?php

namespace App\Services\AiConnector;

use App\Enums\AccessTokenType;
use App\Enums\OAuthScope;
use App\Features\AiConnectorNotice;
use App\Models\McpToolCall;
use App\Models\User;
use App\Services\ConnectedApps;
use App\Services\Dashboards\FirstDashboardState;
use App\Services\Dashboards\SetupChecklist;
use Laravel\Pennant\Feature;

/**
 * The system dashboard's notice for people who never used the AI Connector:
 * a finding about their own spending, and how to connect an assistant to ask
 * about it. The finding is computed here; nothing is sent to any AI.
 *
 * Gone for good once the user connects an assistant or dismisses it.
 */
class ConnectorNotice
{
    public function __construct(
        private ConnectedApps $connectedApps,
        private SetupChecklist $setupChecklist,
        private FirstDashboardState $firstDashboardState,
        private SpendingRise $spendingRise,
    ) {}

    public function isActive(User $user): bool
    {
        return Feature::for($user)->active(AiConnectorNotice::class);
    }

    /**
     * The notice's content, or null when there is none to draw. `finding` is
     * null when nothing rose clearly: the notice then asks a sample question.
     *
     * @return array{oauth_url: string, finding: array<string, mixed>|null}|null
     */
    public function for(User $user): ?array
    {
        if (! $this->isOfferedTo($user) || $this->hasAnotherNudge($user)) {
            return null;
        }

        return [
            'oauth_url' => url('/mcp/oauth'),
            'finding' => $this->spendingRise->for($user),
        ];
    }

    /**
     * Whether the user ever set the connector up, working or not. Three
     * places, because none is complete: the tool call log misses the calls
     * refused to free users, an OAuth app leaves a token even once revoked,
     * and a personal token never goes through OAuth.
     */
    public function hasConnected(User $user): bool
    {
        return McpToolCall::query()->where('user_id', $user->id)->exists()
            || $this->connectedApps->hasEverConnected($user, OAuthScope::Mcp)
            || $user->tokens()->get()->contains(fn ($token): bool => AccessTokenType::opensMcp($token->abilities ?? []));
    }

    public function dismiss(User $user): void
    {
        $user->ai_connector_notice_dismissed_at = now();
        $user->save();
    }

    private function isOfferedTo(User $user): bool
    {
        return $user->ai_connector_notice_dismissed_at === null
            && ! $user->isDemoAccount()
            && ! $user->isPressAccount()
            && ! $this->hasConnected($user);
    }

    /**
     * One nudge at a time: "Finish setting up" and the first-dashboard cards
     * go first.
     */
    private function hasAnotherNudge(User $user): bool
    {
        return $this->firstDashboardState->for($user) !== null
            || $this->setupChecklist->for($user) !== null;
    }
}
