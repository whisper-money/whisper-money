<?php

namespace App\Features;

use App\Models\User;

/**
 * Gates the dashboard notice that teaches how to connect an AI assistant to
 * the AI Connector (the MCP server). Off for everyone until activated per
 * user: with it off, nothing in the app changes.
 *
 * @api
 */
class AiConnectorNotice
{
    /**
     * Resolve the feature's initial value.
     */
    public function resolve(?User $user): bool
    {
        return false;
    }
}
