<?php

namespace Tests\Support\Parity;

use Closure;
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
 * the process exits, or when it dies without exiting cleanly.
 */
final class RustServer
{
    private const string BINARY = 'whisper-money';

    private const int BOOT_TIMEOUT_SECONDS = 30;

    /**
     * Tries at a new port when the server exits while starting: another worker can take the free
     * port between `freePort()` and the server binding it.
     */
    private const int START_ATTEMPTS = 3;

    /**
     * Runs the server with its output in a log file (a pipe nobody reads would fill up and block
     * it), and stops it when the PHP process that started it is gone, even after a `kill -9`
     * that runs no shutdown function. Arguments: server binary, log file, PHP process ID.
     */
    private const string SUPERVISOR = <<<'SH'
        "$1" >"$2" 2>&1 &
        server=$!
        trap 'kill $server 2>/dev/null; exit 0' INT TERM
        while kill -0 "$3" 2>/dev/null && kill -0 $server 2>/dev/null; do sleep 1; done
        kill $server 2>/dev/null
        SH;

    private static ?self $running = null;

    private function __construct(
        public readonly string $url,
        private readonly ?Process $process = null,
        private readonly ?string $log = null,
    ) {}

    /**
     * The server for this process, started on first use.
     *
     * @param  Closure(): array<string, string>  $environment  What a started server runs with
     *                                                         (database, app key…), read only when one is started.
     */
    public static function for(Closure $environment): self
    {
        if (self::$running !== null) {
            return self::$running;
        }

        $external = ParityTarget::environment('PARITY_RUST_URL');

        if ($external !== null && ParityTarget::environment('TEST_TOKEN') !== null) {
            throw new RuntimeException('PARITY_RUST_URL serves one test at a time: run without --parallel, or unset it so each worker starts its own server.');
        }

        return self::$running = $external !== null
            ? new self(rtrim($external, '/'))
            : self::start($environment());
    }

    public function stop(): void
    {
        $this->process?->stop(5);
    }

    /**
     * `rust/` at the repository root: the Cargo package, and the working directory of the server.
     */
    private static function directory(): string
    {
        return dirname(__DIR__, 3).'/rust';
    }

    /**
     * The server binary: the one `PARITY_RUST_BINARY` names (CI builds it once and hands it to
     * every job), or one built here with the `/_test/*` hooks. Cargo holds a lock on the target
     * directory, so parallel workers that ask at once wait for one build and find the rest done.
     */
    private static function binary(): string
    {
        $prebuilt = ParityTarget::environment('PARITY_RUST_BINARY');

        if ($prebuilt !== null) {
            // Absolute: the server runs from rust/, not from where the tests started.
            $path = realpath($prebuilt);

            return $path !== false && is_executable($path)
                ? $path
                : throw new RuntimeException("PARITY_RUST_BINARY is not an executable file: {$prebuilt}");
        }

        $build = new Process([self::cargo(), 'build', '--features', 'test-hooks'], self::directory(), timeout: null);
        $build->run();

        if (! $build->isSuccessful()) {
            throw new RuntimeException("Building the Rust server failed:\n".$build->getErrorOutput());
        }

        return self::directory().'/target/debug/'.self::BINARY;
    }

    /**
     * @param  array<string, string>  $environment
     */
    private static function start(array $environment): self
    {
        $binary = self::binary();

        for ($attempt = 1; ; $attempt++) {
            try {
                return self::launch($binary, self::freePort(), $environment);
            } catch (RustServerExited $exited) {
                if ($attempt === self::START_ATTEMPTS) {
                    throw $exited;
                }
            }
        }
    }

    /**
     * @param  array<string, string>  $environment
     */
    private static function launch(string $binary, int $port, array $environment): self
    {
        $log = sys_get_temp_dir()."/parity-rust-server-{$port}.log";

        $process = new Process(
            ['sh', '-c', self::SUPERVISOR, 'parity-rust-server', $binary, $log, (string) getmypid()],
            self::directory(),
            [
                ...$environment,
                'SERVER_HOST' => '127.0.0.1',
                'SERVER_PORT' => (string) $port,
                // A URL replaces the DB_* variables the server is given.
                'DATABASE_URL' => false,
                // As rust/.cargo/config.toml, which only cargo reads.
                'RUST_MIN_STACK' => '8388608',
            ],
            timeout: null,
        );
        $process->disableOutput();
        $process->start();

        $server = new self("http://127.0.0.1:{$port}", $process, $log);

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
                throw new RustServerExited("The Rust server exited while starting:\n".$this->logTail());
            }

            // Until it says so, what answers at the URL may be another worker's server, holding the
            // port this one couldn't bind.
            if (! $this->announcesItsUrl()) {
                usleep(50_000);

                continue;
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

        throw new RuntimeException("The Rust server at {$this->url} wasn't healthy after ".self::BOOT_TIMEOUT_SECONDS." seconds:\n".$this->logTail());
    }

    /**
     * Whether the server's own log says it listens at its URL, which it prints once it has bound
     * the port. A server started at a URL it doesn't own has no log to read and is taken at its word.
     */
    private function announcesItsUrl(): bool
    {
        if ($this->log === null) {
            return true;
        }

        $log = @file_get_contents($this->log);

        return $log !== false && str_contains($log, "Server running at `{$this->url}`");
    }

    private function logTail(): string
    {
        $log = $this->log === null ? false : @file_get_contents($this->log);

        return $log === false ? '' : substr($log, -4000);
    }

    /**
     * A port nothing listens on, from the OS. Another process could take it before the server
     * binds it: the server then exits while starting, and `start()` tries another.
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
