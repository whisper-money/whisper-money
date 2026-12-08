<?php

namespace App\Services\Parity\Tests;

use PhpParser\Node;
use PhpParser\Node\Expr;
use PhpParser\Node\Expr\FuncCall;
use PhpParser\Node\Expr\MethodCall;
use PhpParser\Node\Expr\NullsafeMethodCall;
use PhpParser\Node\Expr\PropertyFetch;
use PhpParser\Node\Expr\StaticCall;
use PhpParser\Node\Expr\Variable;
use PhpParser\Node\Identifier;
use PhpParser\Node\Name;

/**
 * The code a test runs (its body, hooks and helpers), indexed by the calls it makes,
 * so each classification rule asks a question instead of walking the AST itself.
 *
 * Names are compared case-insensitively, as PHP resolves them.
 */
final readonly class TestScope
{
    /**
     * @var list<MethodCall|NullsafeMethodCall>
     */
    private array $methodCalls;

    /**
     * @var list<StaticCall>
     */
    private array $staticCalls;

    /**
     * @var list<FuncCall>
     */
    private array $functionCalls;

    /**
     * @param  list<FuncCall|MethodCall|NullsafeMethodCall|StaticCall>  $calls  Every call the test's code makes.
     */
    public function __construct(public Suite $suite, array $calls)
    {
        $this->methodCalls = array_values(array_filter($calls, fn (Node $call): bool => $call instanceof MethodCall || $call instanceof NullsafeMethodCall));
        $this->staticCalls = array_values(array_filter($calls, fn (Node $call): bool => $call instanceof StaticCall));
        $this->functionCalls = array_values(array_filter($calls, fn (Node $call): bool => $call instanceof FuncCall));
    }

    /**
     * Whether the test calls one of these methods of its own test case: `$this->get()`,
     * `$this->actingAs($u)->post()`, `test()->mock()` or the `Pest\Laravel\get()` function.
     *
     * @param  list<string>  $methods
     */
    public function callsTestCase(array $methods): bool
    {
        $methods = array_map(strtolower(...), $methods);

        foreach ($this->methodCalls as $call) {
            if (in_array($this->identifier($call->name), $methods, true) && $this->isTestCase($this->chainRoot($call->var))) {
                return true;
            }
        }

        foreach ($this->functionCalls as $call) {
            if ($this->isPestLaravelFunction($call) && in_array($this->identifier($call->name), $methods, true)) {
                return true;
            }
        }

        return false;
    }

    /**
     * The `Class::method` calls the test makes among these, by class short name.
     * `*` matches any class or method.
     *
     * @param  list<string>  $classes
     * @param  list<string>  $methods
     * @return list<string>
     */
    public function staticCalls(array $classes, array $methods): array
    {
        $found = [];

        foreach ($this->staticCalls as $call) {
            $class = $call->class instanceof Name ? $call->class->getLast() : null;
            $method = $call->name instanceof Identifier ? $call->name->toString() : null;

            if ($class !== null && $method !== null && $this->matches($class, $classes) && $this->matches($method, $methods)) {
                $found[] = "{$class}::{$method}";
            }
        }

        return $found;
    }

    /**
     * Whether the test calls one of these global functions, optionally only with
     * arguments that $accepts.
     *
     * @param  list<string>  $functions
     * @param  (callable(FuncCall): bool)|null  $accepts
     */
    public function callsFunction(array $functions, ?callable $accepts = null): bool
    {
        foreach ($this->functionCalls as $call) {
            if ($this->matches($this->identifier($call->name) ?? '', $functions) && ($accepts === null || $accepts($call))) {
                return true;
            }
        }

        return false;
    }

    /**
     * Whether the test calls one of these methods on the result of a global function
     * (`app()->instance()`) or on `$this->app` (`$this->app->bind()`).
     *
     * @param  list<string>  $receivers  Function names, or `$this->app`.
     * @param  list<string>  $methods
     */
    public function callsMethodOn(array $receivers, array $methods): bool
    {
        foreach ($this->methodCalls as $call) {
            if ($this->matches($this->identifier($call->name) ?? '', $methods) && $this->matches($this->receiver($call->var), $receivers)) {
                return true;
            }
        }

        return false;
    }

    private function receiver(Expr $var): string
    {
        if ($var instanceof FuncCall) {
            return $this->identifier($var->name) ?? '';
        }

        if ($var instanceof PropertyFetch && $var->var instanceof Variable && $var->var->name === 'this') {
            return '$this->'.$this->identifier($var->name);
        }

        return '';
    }

    private function chainRoot(Expr $expr): Expr
    {
        while ($expr instanceof MethodCall || $expr instanceof NullsafeMethodCall) {
            $expr = $expr->var;
        }

        return $expr;
    }

    private function isTestCase(Expr $root): bool
    {
        if ($root instanceof Variable) {
            return $root->name === 'this';
        }

        return $root instanceof FuncCall
            && ($this->identifier($root->name) === 'test' || $this->isPestLaravelFunction($root));
    }

    private function isPestLaravelFunction(FuncCall $call): bool
    {
        return $call->name instanceof Name && str_starts_with(strtolower($call->name->toString()), 'pest\\laravel\\');
    }

    /**
     * The lowercased last segment of a static name, or null for a dynamic one.
     */
    private function identifier(Node $name): ?string
    {
        return match (true) {
            $name instanceof Name => strtolower($name->getLast()),
            $name instanceof Identifier => strtolower($name->toString()),
            default => null,
        };
    }

    /**
     * @param  list<string>  $candidates
     */
    private function matches(string $value, array $candidates): bool
    {
        foreach ($candidates as $candidate) {
            if ($candidate === '*' || strcasecmp($candidate, $value) === 0) {
                return true;
            }
        }

        return false;
    }
}
