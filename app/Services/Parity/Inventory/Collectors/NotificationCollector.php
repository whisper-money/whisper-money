<?php

namespace App\Services\Parity\Inventory\Collectors;

use Illuminate\Notifications\Notification;
use ReflectionClass;

/**
 * Every notification class under `app/Notifications`.
 */
class NotificationCollector extends ConstructedClassCollector
{
    public function kind(): string
    {
        return 'notification';
    }

    protected function directory(): string
    {
        return 'Notifications';
    }

    protected function accepts(ReflectionClass $class): bool
    {
        return parent::accepts($class) && $class->isSubclassOf(Notification::class);
    }
}
