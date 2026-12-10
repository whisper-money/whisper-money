<?php

namespace Tests\Support\Parity;

use Closure;
use Illuminate\Contracts\Foundation\Application;
use Illuminate\Contracts\Http\Kernel;
use Illuminate\Http\Request;
use Symfony\Component\HttpFoundation\Response;

/**
 * The HTTP kernel against the Rust server: a request handled in process goes to Rust as the
 * test's own requests do. Requests a test makes through its `TestCase` never get here; this
 * catches the ones that bypass it, such as Inertia's `reload()` and `reloadOnly()`, which send
 * the partial reload through their own `MakesHttpRequests` and would otherwise ask PHP.
 */
final readonly class RustHttpKernel implements Kernel
{
    /**
     * @param  Closure(Request): Response  $send
     */
    public function __construct(private Kernel $kernel, private Closure $send) {}

    public function bootstrap(): void
    {
        $this->kernel->bootstrap();
    }

    public function handle($request): Response
    {
        return ($this->send)($request);
    }

    /**
     * Rust handled the request: PHP has no terminable middleware or callbacks of its own to run.
     */
    public function terminate($request, $response): void {}

    public function getApplication(): Application
    {
        return $this->kernel->getApplication();
    }
}
