<?php

namespace App\Services\Parity\Inventory\Collectors;

use App\Services\Parity\Inventory\InventoryItem;
use App\Services\Parity\Inventory\Support\SourceLocator;
use Closure;
use Illuminate\Contracts\Events\Dispatcher;
use ReflectionFunction;
use ReflectionMethod;

/**
 * Every listener the app registers (discovered under `app/Listeners` or
 * registered by a provider), with the events it handles. Class listeners read
 * `listener:<Class>@<method>`, closures `listener:closure:<event>@<file>`.
 */
class ListenerCollector implements Collector
{
    public function __construct(
        private Dispatcher $events,
        private SourceLocator $sources,
    ) {}

    public function kind(): string
    {
        return 'listener';
    }

    public function collect(): iterable
    {
        /** @var array<string, array{source: string, events: list<string>}> $listeners */
        $listeners = [];

        foreach ($this->events->getRawListeners() as $event => $registered) {
            foreach ($registered as $listener) {
                [$key, $source] = $this->describe($event, $listener) ?? [null, null];

                if ($key !== null) {
                    $listeners[$key]['source'] = $source;
                    $listeners[$key]['events'][] = $event;
                }
            }
        }

        foreach ($listeners as $key => $listener) {
            $events = array_values(array_unique($listener['events']));
            sort($events);

            yield InventoryItem::make($this->kind(), $key, $listener['source'], ['events' => $events]);
        }
    }

    /**
     * The id key and source of an app listener, or null for a package's own.
     *
     * @return array{string, string}|null
     */
    private function describe(string $event, mixed $listener): ?array
    {
        if ($listener instanceof Closure) {
            $reflection = new ReflectionFunction($listener);
            $source = $this->sources->of($reflection);

            return $this->isApp($source) ? ["closure:{$event}@".strtok($source, ':'), $source] : null;
        }

        $listener = is_array($listener) ? implode('@', $listener) : (string) $listener;
        [$class, $method] = array_pad(explode('@', $listener, 2), 2, 'handle');

        if (! class_exists($class) || ! method_exists($class, $method)) {
            return null;
        }

        $source = $this->sources->of(new ReflectionMethod($class, $method));

        return $this->isApp($source) ? ["{$class}@{$method}", $source] : null;
    }

    private function isApp(string $source): bool
    {
        return str_starts_with($source, 'app/');
    }
}
