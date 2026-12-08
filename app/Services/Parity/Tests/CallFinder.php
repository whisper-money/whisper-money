<?php

namespace App\Services\Parity\Tests;

use PhpParser\Node;
use PhpParser\Node\Expr\FuncCall;
use PhpParser\Node\Expr\MethodCall;
use PhpParser\Node\Expr\NullsafeMethodCall;
use PhpParser\Node\Expr\StaticCall;
use PhpParser\NodeFinder;

/**
 * The calls inside a node, memoized per node: file hooks and `tests/Pest.php`
 * helpers are shared by thousands of tests, so each is walked once.
 */
final class CallFinder
{
    /**
     * @var array<int, list<FuncCall|MethodCall|NullsafeMethodCall|StaticCall>>
     */
    private array $calls = [];

    private NodeFinder $finder;

    public function __construct()
    {
        $this->finder = new NodeFinder;
    }

    /**
     * @param  list<Node>  $nodes
     * @return list<FuncCall|MethodCall|NullsafeMethodCall|StaticCall>
     */
    public function in(array $nodes): array
    {
        $calls = [];

        foreach ($nodes as $node) {
            $calls = [...$calls, ...($this->calls[spl_object_id($node)] ??= $this->find($node))];
        }

        return $calls;
    }

    /**
     * @return list<FuncCall|MethodCall|NullsafeMethodCall|StaticCall>
     */
    private function find(Node $node): array
    {
        /** @var list<FuncCall|MethodCall|NullsafeMethodCall|StaticCall> */
        return $this->finder->find($node, fn (Node $node): bool => $node instanceof MethodCall
            || $node instanceof NullsafeMethodCall
            || $node instanceof StaticCall
            || $node instanceof FuncCall);
    }
}
