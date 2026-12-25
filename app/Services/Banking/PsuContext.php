<?php

namespace App\Services\Banking;

/**
 * The PSU headers the sync running right now may send, if it was started by
 * the user rather than by the schedule.
 *
 * Bound as a scoped instance, so the queue worker drops it between jobs: a
 * scheduled sync that follows an online one on the same worker must not
 * inherit its headers. The job still clears it when it is done.
 */
final class PsuContext
{
    private ?PsuHeaders $headers = null;

    public function use(?PsuHeaders $headers): void
    {
        $this->headers = $headers;
    }

    /**
     * @return array<string, string>
     */
    public function headers(): array
    {
        return $this->headers?->headers ?? [];
    }
}
