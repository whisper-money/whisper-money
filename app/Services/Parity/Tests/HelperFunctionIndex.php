<?php

namespace App\Services\Parity\Tests;

use PhpParser\Node;
use PhpParser\Node\Expr\FuncCall;
use PhpParser\Node\Name;
use PhpParser\Node\Stmt\Function_;
use PhpParser\NodeFinder;

/**
 * The global helper functions the test files declare (`tests/Pest.php` and any test
 * file), so a test that calls `bindMockStripeClient()` is judged by what that helper
 * does, not only by its own body.
 */
final class HelperFunctionIndex
{
    /**
     * @var array<string, Function_>
     */
    private array $functions = [];

    public function __construct(private readonly CallFinder $calls) {}

    /**
     * @param  list<Node>  $ast
     */
    public function add(array $ast): void
    {
        foreach ((new NodeFinder)->findInstanceOf($ast, Function_::class) as $function) {
            $this->functions[strtolower($function->name->toString())] = $function;
        }
    }

    /**
     * The scope plus the body of every helper it calls, transitively.
     *
     * @param  list<Node>  $scope
     * @return list<Node>
     */
    public function expand(array $scope): array
    {
        $pending = $scope;
        $included = [];

        while ($pending !== []) {
            $called = $this->calledHelpers($pending, $included);
            $pending = [];

            foreach ($called as $name => $function) {
                $included[$name] = true;
                $pending[] = $function;
                $scope[] = $function;
            }
        }

        return $scope;
    }

    /**
     * @param  list<Node>  $nodes
     * @param  array<string, true>  $included
     * @return array<string, Function_>
     */
    private function calledHelpers(array $nodes, array $included): array
    {
        $called = [];

        foreach ($this->calls->in($nodes) as $call) {
            $name = $call instanceof FuncCall && $call->name instanceof Name ? strtolower($call->name->getLast()) : null;

            if ($name !== null && isset($this->functions[$name]) && ! isset($included[$name])) {
                $called[$name] = $this->functions[$name];
            }
        }

        return $called;
    }
}
