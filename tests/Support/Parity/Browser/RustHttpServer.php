<?php

namespace Tests\Support\Parity\Browser;

use Amp\Http\Server\DefaultErrorHandler;
use Amp\Http\Server\Driver\DefaultHttpDriverFactory;
use Amp\Http\Server\HttpServer as AmpHttpServer;
use Amp\Http\Server\HttpServerStatus;
use Amp\Http\Server\Request;
use Amp\Http\Server\RequestHandler\ClosureRequestHandler;
use Amp\Http\Server\Response;
use Amp\Http\Server\SocketHttpServer;
use Illuminate\Routing\UrlGenerator;
use Illuminate\Support\Uri;
use Pest\Browser\Contracts\HttpServer;
use Pest\Browser\Execution;
use Pest\Browser\ServerManager;
use Pest\Browser\Support\Port;
use Pest\TestSuite;
use Psr\Log\NullLogger;
use RuntimeException;
use Tests\Support\Parity\ParityTarget;
use Tests\Support\Parity\RustClient;
use Throwable;

/**
 * The HTTP server a browser test's `visit()` reaches in rust mode (`PARITY_TARGET=rust`), in place
 * of the plugin's in-process Laravel server: it listens on a free port in the test process and
 * proxies every request to the Rust server the test drives (see {@see RustBrowserProxy}).
 *
 * The Rust server itself serves the pages and the PHP app's Vite build (`public/build`, through
 * `APP_BASE_PATH=..`), so what the browser shows is entirely Rust's answer.
 */
final class RustHttpServer implements HttpServer
{
    private ?AmpHttpServer $socket = null;

    private ?RustBrowserProxy $proxy = null;

    private ?Throwable $lastThrowable = null;

    public function __construct(
        private readonly string $host,
        private readonly int $port,
    ) {}

    /**
     * Has the browser plugin use this server when the suite runs against Rust.
     */
    public static function registerWhenTargetingRust(): void
    {
        if (ParityTarget::isRust()) {
            pest()->browser()->httpServer(fn (): self => new self(ServerManager::DEFAULT_HOST, Port::find()));
        }
    }

    public function start(): void
    {
        if ($this->socket instanceof AmpHttpServer) {
            return;
        }

        $this->socket = SocketHttpServer::createForDirectAccess(
            logger: $logger = new NullLogger,
            httpDriverFactory: new DefaultHttpDriverFactory(logger: $logger, bodySizeLimit: 64 * 1024 * 1024),
        );

        $this->socket->expose("{$this->host}:{$this->port}");
        $this->socket->start(new ClosureRequestHandler($this->handle(...)), new DefaultErrorHandler);
    }

    public function stop(): void
    {
        if ($this->socket instanceof AmpHttpServer
            && in_array($this->socket->getStatus(), [HttpServerStatus::Starting, HttpServerStatus::Started], true)) {
            $this->socket->stop();
        }

        $this->socket = null;
    }

    public function rewrite(string $url): string
    {
        if (str_starts_with($url, 'http://') || str_starts_with($url, 'https://')) {
            return $url;
        }

        $parts = parse_url('/'.ltrim($url, '/'));
        parse_str($parts['query'] ?? '', $query);

        return (string) Uri::of($this->url())->withPath($parts['path'] ?? '/')->withQuery($query);
    }

    /**
     * Called after each browser test.
     */
    public function flush(): void
    {
        if ($this->socket instanceof AmpHttpServer) {
            Execution::instance()->tick();
        }

        $this->proxy?->reset();
        $this->lastThrowable = null;
    }

    /**
     * Called by every browser test before its first `visit()`, once the test has started the Rust
     * server: points `route()`, `url()` and `config('app.url')` at this server, as the plugin's
     * own server does, so absolute URLs a test builds reach Rust too.
     */
    public function bootstrap(): void
    {
        $this->start();

        $this->proxy ??= new RustBrowserProxy($this->url(), (string) config('app.url'), (string) config('session.cookie'));

        config(['app.url' => $this->url()]);

        if (app()->bound('url')) {
            $urls = app(UrlGenerator::class);

            $urls->forceScheme('http');
            $urls->useOrigin($this->url());
            $urls->useAssetOrigin($this->url());
        }
    }

    /**
     * Why the last request couldn't reach the Rust server, if it couldn't. The plugin adds it to
     * a failed browser assertion's message.
     */
    public function lastThrowable(): ?Throwable
    {
        return $this->lastThrowable;
    }

    /**
     * An error response from Rust is what's being measured, not a failure of the test's own code:
     * it shows in the browser and fails the test's assertions there.
     */
    public function throwLastThrowableIfNeeded(): void
    {
        //
    }

    private function url(): string
    {
        return "http://{$this->host}:{$this->port}";
    }

    private function handle(Request $request): Response
    {
        if (! Execution::instance()->isWaiting()) {
            Execution::instance()->tick();
        }

        $uri = $request->getUri();
        $target = ($uri->getPath() === '' ? '/' : $uri->getPath()).($uri->getQuery() === '' ? '' : '?'.$uri->getQuery());

        try {
            $response = $this->proxy()->forward(
                $this->rustClient(syncState: ! is_file(public_path($uri->getPath()))),
                $request->getMethod(),
                $target,
                $request->getHeaders(),
                $request->getBody()->buffer(),
                fn () => TestSuite::getInstance()->test?->followBrowserSession(),
            );
        } catch (Throwable $e) {
            $this->lastThrowable = $e;

            return new Response(502, ['content-type' => 'text/plain'], "The Rust server didn't answer: {$e->getMessage()}");
        }

        return new Response($response->getStatusCode(), $response->getHeaders(), (string) $response->getBody());
    }

    private function proxy(): RustBrowserProxy
    {
        return $this->proxy ?? throw new RuntimeException('The browser server was not bootstrapped.');
    }

    /**
     * The running test's client (its Rust server and the cookie jar `actingAs()` logged in with),
     * once Rust has caught up with what the test changed. Files of `public/` (the Vite build) skip
     * that round trip: what Rust serves for them doesn't depend on the test's state.
     */
    private function rustClient(bool $syncState): RustClient
    {
        $test = TestSuite::getInstance()->test;

        $client = $test !== null && method_exists($test, 'prepareRustForBrowserRequest') ? $test->prepareRustForBrowserRequest($syncState) : null;

        return $client instanceof RustClient
            ? $client
            : throw new RuntimeException('No Rust server for this browser test: it runs only with PARITY_TARGET=rust.');
    }
}
