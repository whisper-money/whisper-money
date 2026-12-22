<?php

namespace App\Console\Commands;

use App\Services\Parity\JsonFile;
use App\Services\Parity\Progress\MigrationProgress;
use App\Services\Parity\Progress\ProgressMarkdown;
use App\Services\Parity\Progress\ReadmeBlock;
use App\Services\Parity\Score\InvalidScoreInputException;
use Illuminate\Console\Command;

/**
 * Writes the "Rust migration progress" section of the README from the committed parity files.
 * `parity:inventory` and `parity:score --update-baseline` run it, and CI runs `--check`.
 */
class ParityProgressCommand extends Command
{
    /**
     * The committed parity files the progress is made from.
     *
     * @var array{tests: string, inventory: string, baseline: string, scope: string}
     */
    private const array DEFAULT_PATHS = [
        'tests' => 'parity/tests.json',
        'inventory' => 'parity/inventory.json',
        'baseline' => 'parity/baseline.json',
        'scope' => 'parity/out-of-scope.json',
    ];

    protected $signature = 'parity:progress
        {--tests=parity/tests.json : The test catalog}
        {--inventory=parity/inventory.json : The inventory}
        {--baseline=parity/baseline.json : The baseline (its tests, and the schema floor)}
        {--scope=parity/out-of-scope.json : The tests and inventory items not counted, with a reason}
        {--readme=README.md : The README holding the progress block between its markers}
        {--check : Write nothing; fail when the README\'s block is not what the files give}';

    protected $description = 'Write the Rust migration progress (behaviour, inventory, schema) into the README, from the committed parity files';

    public function handle(ProgressMarkdown $markdown): int
    {
        $readmePath = $this->path('readme');

        try {
            $progress = MigrationProgress::fromFiles(['tests' => $this->path('tests'), 'inventory' => $this->path('inventory'), 'baseline' => $this->path('baseline'), 'scope' => $this->path('scope')]);
            $readme = is_file($readmePath) ? (string) file_get_contents($readmePath) : throw new InvalidScoreInputException("{$readmePath} does not exist.");
            $updated = ReadmeBlock::replace($readme, $markdown->render($progress));
        } catch (InvalidScoreInputException $exception) {
            $this->components->error($exception->getMessage());

            return self::INVALID;
        }

        if ($this->option('check')) {
            return $this->check($readme === $updated);
        }

        if ($readme !== $updated) {
            JsonFile::put($readmePath, $updated);
        }

        $this->components->info("Rust migration {$progress->overall()} % complete: wrote the progress into {$this->option('readme')}.");

        return self::SUCCESS;
    }

    /**
     * Rewrites the README's progress from another parity command, when the files that command
     * worked on are the committed ones (`$paths` as its options give them, by
     * {@see self::DEFAULT_PATHS} key): a run on scratch copies, as in tests, leaves it alone.
     *
     * @param  array<string, string>  $paths
     * @return int the exit code of `parity:progress`, SUCCESS when it didn't run
     */
    public static function refreshFrom(Command $command, array $paths): int
    {
        $absolute = fn (string $path): string => str_starts_with($path, '/') ? $path : base_path($path);

        foreach ($paths as $key => $path) {
            $committed = realpath($absolute(self::DEFAULT_PATHS[$key] ?? ''));

            if ($committed === false || realpath($absolute($path)) !== $committed) {
                return self::SUCCESS;
            }
        }

        return $command->call('parity:progress');
    }

    private function check(bool $current): int
    {
        if ($current) {
            $this->components->info('The README\'s migration progress is up to date.');

            return self::SUCCESS;
        }

        $this->components->error('The README\'s migration progress is out of date: run `php artisan parity:progress` and commit README.md.');

        return self::FAILURE;
    }

    private function path(string $option): string
    {
        $path = (string) $this->option($option);

        return str_starts_with($path, '/') ? $path : base_path($path);
    }
}
