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
 * Run on demand (in the PRs that sync `main`, for instance), never by the other parity commands
 * or CI: a block every PR rewrote would make each merge conflict with every open PR.
 */
class ParityProgressCommand extends Command
{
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
