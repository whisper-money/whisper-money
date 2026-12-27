<?php

use App\Services\Parity\Schema\ParityDatabase;
use App\Services\Parity\Schema\RustSchemaMigrator;
use Illuminate\Process\PendingProcess;
use Illuminate\Support\Facades\Process;

beforeEach(function () {
    Process::fake();
    $this->database = ParityDatabase::recreate(config('database.default'), 'parity_migrator_test');
});

afterEach(function () {
    putenv('PARITY_RUST_BINARY');
    $this->database->drop();
});

it('migrates with the built server PARITY_RUST_BINARY names, by its absolute path', function () {
    putenv('PARITY_RUST_BINARY=artisan');

    (new RustSchemaMigrator)->migrate($this->database);

    Process::assertRan(fn (PendingProcess $process): bool => $process->command === [base_path('artisan'), 'migrate:fresh', '--force']);
});

it('refuses a PARITY_RUST_BINARY that cannot run', function () {
    putenv('PARITY_RUST_BINARY=build/no-such-server');

    (new RustSchemaMigrator)->migrate($this->database);
})->throws(RuntimeException::class, 'PARITY_RUST_BINARY is not an executable file: build/no-such-server');
