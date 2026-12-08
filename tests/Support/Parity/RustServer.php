<?php

namespace Tests\Support\Parity;

use GuzzleHttp\Client;
use GuzzleHttp\Exception\GuzzleException;
use RuntimeException;
use Symfony\Component\Process\ExecutableFinder;
use Symfony\Component\Process\Process;

/**
 * The Rust server a rust-mode run sends its requests to: the one `PARITY_RUST_URL` points at, or
 * one this test process builds and starts itself.
 *
 * One server serves one test at a time and holds one clock, so each test process (each
 * `--parallel` worker) starts its own, on a free port, against its own database. It is started
 * lazily by the first test, once that test has created the worker's database, and stopped when
 * the process exits.
 */
final class RustServer
{
    private const string BINARY = 'whisper-money';

    private const int BOOT_TIMEOUT_SECONDS = 30;

    private static ?self $running = null;

    private static bool $built = false;

    private function __construct(public readonly string $url, private readonly ?Process $process = null) {}

    /**
     * The server for this process, started on first use.
     *
     * @param  array<string, string>  $environment  What a started server runs with (database, app key…).
     */
    public static function for(array $environment): self
    {
        if (self::$running !== null) {
            return self::$running;
        }

        $external = ParityTarget::environment('PARITY_RUST_URL');

        return self::$running = $external !== null
            ? new self(rtrim($external, '/'))
            : self::start($environment);
    }

    /**
     * `rust/` at the repository root: the Cargo package, and the working directory of the server.
     */
    public static function directory(): string
    {
        return dirname(__DIR__, 3).'/rust';
    }

    /**
     * Builds the server with the `/_test/*` hooks. Cargo holds a lock on the target directory, so
     * parallel workers that ask at once wait for one build and find the rest already done.
     */
    public static function build(): void
    {
        if (self::$built) {
            return;
        }

        $build = new Process([self::cargo(), 'build', '--features', 'test-hooks'], self::directory(), timeout: null);
        $build->run();

        if (! $build->isSuccessful()) {
            throw new RuntimeException("Building the Rust server failed:\n".$build->getErrorOutput());
        }

        self::$built = true;
    }

    public function stop(): void
    {
        $this->process?->stop(5);
    }

    /**
     * @param  array<string, string>  $environment
     */
    private static function start(array $environment): self
    {
        self::build();

        $port = self::freePort();
        $url = "http://127.0.0.1:{$port}";

        $process = new Process(
            [self::directory().'/target/debug/'.self::BINARY],
            self::directory(),
            [
                ...$environment,
                'SERVER_HOST' => '127.0.0.1',
                'SERVER_PORT' => (string) $port,
                // A URL replaces the DB_* variables the server is given.
                'DATABASE_URL' => false,
            ],
            timeout: null,
        );
        $process->start();

        $server = new self($url, $process);

        register_shutdown_function($server->stop(...));

        $server->waitUntilHealthy();

        return $server;
    }

    private function waitUntilHealthy(): void
    {
        $client = new Client(['timeout' => 1, 'http_errors' => false]);
        $deadline = microtime(true) + self::BOOT_TIMEOUT_SECONDS;

        while (microtime(true) < $deadline) {
            if ($this->process?->isRunning() === false) {
                throw new RuntimeException("The Rust server exited while starting:\n".$this->process->getErrorOutput());
            }

            try {
                if ($client->get($this->url.'/_test/health')->getStatusCode() === 200) {
                    return;
                }
            } catch (GuzzleException) {
                // Not listening yet.
            }

            usleep(50_000);
        }

        $this->stop();

        throw new RuntimeException("The Rust server at {$this->url} wasn't healthy after ".self::BOOT_TIMEOUT_SECONDS." seconds:\n".$this->process?->getErrorOutput());
    }

    /**
     * A port nothing listens on, from the OS. Another process could take it before the server
     * binds it; the health check then fails loudly instead of testing the wrong server.
     */
    private static function freePort(): int
    {
        $socket = stream_socket_server('tcp://127.0.0.1:0', $code, $message);

        if ($socket === false) {
            throw new RuntimeException("No free port for the Rust server: {$message}");
        }

        $name = (string) stream_socket_get_name($socket, false);
        fclose($socket);

        return (int) substr($name, strrpos($name, ':') + 1);
    }

    private static function cargo(): string
    {
        return (new ExecutableFinder)->find('cargo', extraDirs: [getenv('HOME').'/.cargo/bin'])
            ?? throw new RuntimeException('cargo is not installed: see rust/README.md.');
    }
}
