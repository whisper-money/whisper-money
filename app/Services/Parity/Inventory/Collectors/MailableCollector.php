<?php

namespace App\Services\Parity\Inventory\Collectors;

use Illuminate\Mail\Mailable;
use ReflectionClass;

/**
 * Every mailable class under `app/Mail`.
 */
class MailableCollector extends ConstructedClassCollector
{
    public function kind(): string
    {
        return 'mailable';
    }

    protected function directory(): string
    {
        return 'Mail';
    }

    protected function accepts(ReflectionClass $class): bool
    {
        return parent::accepts($class) && $class->isSubclassOf(Mailable::class);
    }
}
