<?php

namespace App\Services\Parity\Inventory\Collectors;

use App\Services\Parity\Inventory\InventoryItem;
use App\Services\Parity\Inventory\Support\SourceLocator;
use Illuminate\Console\Scheduling\CallbackEvent;
use Illuminate\Console\Scheduling\Event;
use Illuminate\Console\Scheduling\Schedule;

/**
 * Every scheduled task (`routes/console.php`), keyed by what runs:
 * `schedule:<command line>`. When it runs is in the signature, so changing a
 * cadence keeps the id.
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
        /** @var array<string, int> $seen how many earlier events each source needle matched */
        $seen = [];

        foreach ($this->schedule->events() as $event) {
            $task = $this->task($event);

            yield InventoryItem::make($this->kind(), $task, $this->source($task, $seen), [
                'task' => $task,
                'expression' => $event->expression,
                'timezone' => is_string($event->timezone) ? $event->timezone : $event->timezone?->getName(),
                'without_overlapping' => $event->withoutOverlapping,
                'on_one_server' => $event->onOneServer,
            ]);
        }
    }

    /**
     * The line scheduling $task: the one with the whole command line when it
     * is written as one string, else the line naming the command. Events are
     * read in the file's order, so the nth event naming a command is on the
     * nth line naming it.
     *
     * @param  array<string, int>  $seen
     */
    private function source(string $task, array &$seen): string
    {
        $needle = $this->sources->lineOf(self::SCHEDULE_FILE, "'{$task}'") !== null ? "'{$task}'" : "'".strtok($task, ' ');
        $index = $seen[$needle] = ($seen[$needle] ?? -1) + 1;

        $lines = $this->sources->linesOf(self::SCHEDULE_FILE, $needle);

        // Events a loop schedules share its one line.
        return $lines[min($index, count($lines) - 1)] ?? self::SCHEDULE_FILE.':1';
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
