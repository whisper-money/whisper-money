<?php

namespace App\Services\Forecast;

use App\Models\User;
use App\Services\Forecast\Data\NewForecastLine;
use Illuminate\Contracts\Session\Session;

/**
 * The line the user is simulating on the forecast page: one charge, income
 * or transfer they are thinking of, which the page works the forecast out
 * with until they keep it as a line of their plan or discard it. It is
 * never stored with the forecast: it lives in the session, one per space,
 * so it follows the user from one account to another and across horizons,
 * and ends with the session.
 *
 * It holds the fields of the "add" sheet as they were validated
 * (StoreForecastItemRequest), so the sheet can open on them again.
 */
class ForecastSimulation
{
    public function __construct(private readonly Session $session) {}

    /**
     * @param  array<string, mixed>  $fields
     */
    public function put(User $user, string $spaceId, array $fields): void
    {
        $this->session->put($this->key($user, $spaceId), $fields);
    }

    /**
     * The fields of the line being simulated, if any.
     *
     * @return array<string, mixed>|null
     */
    public function fields(User $user, string $spaceId): ?array
    {
        $fields = $this->session->get($this->key($user, $spaceId));

        return is_array($fields) ? $fields : null;
    }

    public function line(User $user, string $spaceId): ?NewForecastLine
    {
        $fields = $this->fields($user, $spaceId);

        return $fields === null ? null : NewForecastLine::fromInput($fields);
    }

    public function forget(User $user, string $spaceId): void
    {
        $this->session->forget($this->key($user, $spaceId));
    }

    private function key(User $user, string $spaceId): string
    {
        return "forecast.simulation.{$user->id}.{$spaceId}";
    }
}
