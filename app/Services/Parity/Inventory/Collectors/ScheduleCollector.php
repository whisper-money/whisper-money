<?php

namespace App\Services\Parity\Inventory\Collectors;

use App\Services\Parity\Inventory\InventoryItem;
use App\Services\Parity\Inventory\Support\SourceLocator;
use Illuminate\Console\Scheduling\CallbackEvent;
use Illuminate\Console\Scheduling\Event;
use Illuminate\Console\Scheduling\Schedule;

/**
 * Every scheduled task (`routes/console.php`), keyed by what runs and when:
 * `schedule:<command> @ <cron expression>`.
 */
class ScheduleCollector implements Collector
{
    private const string SCHEDULE_FILE = 'routes/console.php';

    public function __construct(
        private Schedule $schedule,
        private SourceLocator $sources,
    ) {}

    public function kind(): string
    {
        return 'schedule';
    }

    public function collect(): iterable
    {
        foreach ($this->schedule->events() as $event) {
            $task = $this->task($event);

            yield InventoryItem::make($this->kind(), "{$task} @ {$event->expression}", $this->source($task), [
                'task' => $task,
                'expression' => $event->expression,
                'timezone' => is_string($event->timezone) ? $event->timezone : $event->timezone?->getName(),
                'without_overlapping' => $event->withoutOverlapping,
                'on_one_server' => $event->onOneServer,
            ]);
        }
    }

    /**
     * The line scheduling $task: the whole command line when it is written
     * as one string, else the first line naming the command.
     */
    private function source(string $task): string
    {
        return $this->sources->lineOf(self::SCHEDULE_FILE, "'{$task}'")
            ?? $this->sources->lineOf(self::SCHEDULE_FILE, "'".strtok($task, ' '))
            ?? self::SCHEDULE_FILE.':1';
    }

    /**
     * The Artisan command line without the PHP binary and `artisan` that
     * prefix it, or the description of a callback/job event.
     */
    private function task(Event $event): string
    {
        if ($event instanceof CallbackEvent || $event->command === null) {
            return (string) $event->getSummaryForDisplay();
        }

        return (string) preg_replace("/^.*?'?artisan'?\s+/", '', $event->command);
    }
}
