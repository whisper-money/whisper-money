<?php

namespace App\Enums;

/**
 * What the user does to bring a connection that needs them back: renew the
 * consent at the bank, or paste new API credentials for a broker, exchange
 * or Wise.
 */
enum BankingConnectionUserAction: string
{
    case Reconnect = 'reconnect';
    case UpdateCredentials = 'update_credentials';

    public static function for(BankingProvider $provider): self
    {
        return $provider->usesApiKey() ? self::UpdateCredentials : self::Reconnect;
    }
}
