<?php

namespace App\Services\Parity\Inventory\Collectors;

use App\Services\Parity\Inventory\InventoryItem;
use App\Services\Parity\Inventory\Support\PhpFiles;
use App\Services\Parity\Inventory\Support\SourceLocator;
use Inertia\Inertia;
use PhpParser\Node\Arg;
use PhpParser\Node\Expr\Array_;
use PhpParser\Node\Expr\StaticCall;
use PhpParser\Node\Identifier;
use PhpParser\Node\Name;
use PhpParser\Node\Scalar\String_;

/**
 * Every Inertia page the app renders, read from its `Inertia::render('page',
 * [...])` calls, with the prop keys passed to it. A page rendered from several
 * places lists the union of their props, and `dynamic` when one of them passes
 * a computed array whose keys can't be read statically.
 */
class InertiaPageCollector implements Collector
{
    public function __construct(
        private PhpFiles $files,
        private SourceLocator $sources,
    ) {}

    public function kind(): string
    {
        return 'inertia';
    }

    public function collect(): iterable
    {
        /** @var array<string, array{sources: list<string>, props: list<string>, dynamic: bool}> $pages */
        $pages = [];

        foreach ($this->renders() as [$page, $source, $props]) {
            $pages[$page]['sources'][] = $source;
            $pages[$page]['props'] = [...$pages[$page]['props'] ?? [], ...$props ?? []];
            $pages[$page]['dynamic'] = ($pages[$page]['dynamic'] ?? false) || $props === null;
        }

        foreach ($pages as $page => $render) {
            $props = array_values(array_unique($render['props']));
            sort($props);

            yield InventoryItem::make($this->kind(), $page, $render['sources'][0], [
                'props' => $props,
                'dynamic' => $render['dynamic'],
                'renders' => count($render['sources']),
            ]);
        }
    }

    /**
     * @return iterable<array{string, string, list<string>|null}> page, source and prop keys
     *                                                            (null when not a literal array)
     */
    private function renders(): iterable
    {
        foreach ($this->files->in(['app', 'routes'], 'Inertia::render') as $file) {
            foreach ($this->files->find($file, StaticCall::class) as $call) {
                $page = $call->getArgs()[0]->value ?? null;

                if (! $this->isRender($call) || ! $page instanceof String_) {
                    continue;
                }

                yield [$page->value, $this->sources->at($file, $call->getStartLine()), $this->props($call->getArgs()[1] ?? null)];
            }
        }
    }

    private function isRender(StaticCall $call): bool
    {
        return $call->class instanceof Name && $call->class->toString() === Inertia::class
            && $call->name instanceof Identifier && $call->name->toString() === 'render';
    }

    /**
     * @return list<string>|null
     */
    private function props(?Arg $props): ?array
    {
        if ($props === null) {
            return [];
        }

        if (! $props->value instanceof Array_) {
            return null;
        }

        $keys = [];

        foreach ($props->value->items as $item) {
            if ($item?->key instanceof String_) {
                $keys[] = $item->key->value;
            }
        }

        return $keys;
    }
}
