<?php

namespace Tests\Support\Parity;

use Illuminate\Contracts\View\View;

/**
 * Stands in for the Blade view of an Inertia page Rust rendered, so `assertInertia()` (which reads
 * the `page` view data) works on a response that came over HTTP.
 */
final class InertiaPageView implements View
{
    /**
     * @param  array<string, mixed>  $page
     */
    public function __construct(private array $page) {}

    public function name(): string
    {
        return 'app';
    }

    public function with($key, $value = null): static
    {
        return $this;
    }

    /**
     * @return array{page: array<string, mixed>}
     */
    public function getData(): array
    {
        return ['page' => $this->page];
    }

    /**
     * What `TestResponse::viewData()` and `assertViewHas()` read.
     *
     * @return array{page: array<string, mixed>}
     */
    public function gatherData(): array
    {
        return $this->getData();
    }

    public function render(): string
    {
        return '';
    }
}
