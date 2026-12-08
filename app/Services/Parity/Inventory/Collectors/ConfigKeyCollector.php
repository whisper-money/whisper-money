<?php

namespace App\Services\Parity\Inventory\Collectors;

use App\Services\Parity\Inventory\InventoryItem;
use App\Services\Parity\Inventory\Support\PhpFiles;
use App\Services\Parity\Inventory\Support\SourceLocator;
use Illuminate\Support\Facades\Config;
use PhpParser\Node;
use PhpParser\Node\Expr\FuncCall;
use PhpParser\Node\Expr\MethodCall;
use PhpParser\Node\Expr\StaticCall;
use PhpParser\Node\Scalar\String_;

/**
 * Every config key `app/` reads with a literal key: `config('a.b')`,
 * `config()->string('a.b')` and `Config::get('a.b')`. The source is the first
 * read, in file order; `files` counts the files that read it.
 */
class ConfigKeyCollector implements Collector
{
    private const array READERS = ['get', 'string', 'integer', 'float', 'boolean', 'array', 'collection'];

    /** Text every reader contains (`config(`, `Config::`): files without it aren't parsed. */
    private const string MARKER = 'onfig';

    public function __construct(
        private PhpFiles $files,
        private SourceLocator $sources,
    ) {}

    public function kind(): string
    {
        return 'config';
    }

    public function collect(): iterable
    {
        /** @var array<string, list<string>> $reads key => sources */
        $reads = [];

        foreach ($this->files->in(['app'], self::MARKER) as $file) {
            foreach ($this->files->find($file, Node\Expr\CallLike::class) as $call) {
                $key = $this->key($call);

                if ($key !== null) {
                    $reads[$key][] = $this->sources->at($file, $call->getStartLine());
                }
            }
        }

        foreach ($reads as $key => $sources) {
            yield InventoryItem::make($this->kind(), $key, $sources[0], [
                'files' => count(array_unique(array_map(fn (string $source): string => strtok($source, ':'), $sources))),
            ]);
        }
    }

    /**
     * The literal key a config read takes, or null when $call is not one.
     */
    private function key(Node\Expr\CallLike $call): ?string
    {
        if (! $this->isConfigRead($call) || $call->isFirstClassCallable()) {
            return null;
        }

        $key = $call->getArgs()[0]->value ?? null;

        return $key instanceof String_ ? $key->value : null;
    }

    private function isConfigRead(Node\Expr\CallLike $call): bool
    {
        return match (true) {
            $call instanceof FuncCall => $this->isConfigHelper($call),
            $call instanceof StaticCall => $call->class instanceof Node\Name && $call->class->toString() === Config::class && $this->isReader($call->name),
            $call instanceof MethodCall => $call->var instanceof FuncCall && $this->isConfigHelper($call->var)
                && $call->var->getArgs() === [] && $this->isReader($call->name),
            default => false,
        };
    }

    private function isConfigHelper(FuncCall $call): bool
    {
        return $call->name instanceof Node\Name && $call->name->toLowerString() === 'config';
    }

    private function isReader(Node $name): bool
    {
        return $name instanceof Node\Identifier && in_array($name->toString(), self::READERS, true);
    }
}
