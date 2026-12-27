<?php

namespace App\Services\Parity\Tests;

use PhpParser\Node;
use PhpParser\Node\Arg;
use PhpParser\Node\Expr;
use PhpParser\Node\Expr\BinaryOp\Concat;
use PhpParser\Node\Expr\Closure;
use PhpParser\Node\Expr\FuncCall;
use PhpParser\Node\Expr\MethodCall;
use PhpParser\Node\Expr\NullsafeMethodCall;
use PhpParser\Node\Identifier;
use PhpParser\Node\Name;
use PhpParser\Node\Scalar\String_;
use PhpParser\Node\Stmt;
use PhpParser\Node\Stmt\Expression;
use PhpParser\NodeTraverser;
use PhpParser\NodeVisitor\NameResolver;
use PhpParser\Parser;
use PhpParser\ParserFactory;

/**
 * Finds the Pest tests (`it`, `test`, `todo`, nested in `describe`) of a test file
 * by parsing it, without loading or running it.
 */
final class TestFileScanner
{
    /**
     * Test functions, mapped to the prefix Pest puts in front of their description.
     */
    private const array TEST_FUNCTIONS = ['it' => 'it ', 'test' => '', 'todo' => ''];

    /**
     * Hooks that run around every test of the file or describe they are declared in.
     */
    private const array HOOKS = ['beforeeach', 'aftereach'];

    private Parser $parser;

    public function __construct()
    {
        $this->parser = (new ParserFactory)->createForHostVersion();
    }

    /**
     * Parses PHP code with names resolved, so `Http::fake()` reads as the facade it imports.
     *
     * @return list<Stmt>
     */
    public function parse(string $code): array
    {
        $traverser = new NodeTraverser(new NameResolver);

        /** @var list<Stmt> */
        return $traverser->traverse($this->parser->parse($code) ?? []);
    }

    /**
     * @param  list<Stmt>  $ast
     * @return list<DiscoveredTest>
     */
    public function tests(string $file, Suite $suite, array $ast): array
    {
        return $this->collect($file, $suite, $ast, [], [], true);
    }

    /**
     * The hooks `tests/Pest.php` registers for whole suites, such as
     * `pest()->beforeEach(fn () => ...)->in('Feature', 'Browser')`, by suite name.
     *
     * @param  list<Stmt>  $ast
     * @return array<string, list<Node>>
     */
    public function suiteHooks(array $ast): array
    {
        $hooks = [];

        foreach ($this->rootCalls($ast) as [$statement, $name]) {
            $methods = $name === 'pest' ? $this->chainedMethods($statement->expr) : [];

            if (array_intersect(array_keys($methods), self::HOOKS) === []) {
                continue;
            }

            foreach ($methods['in'] ?? [] as $suite) {
                $hooks[$suite][] = $statement;
            }
        }

        return $hooks;
    }

    /**
     * The methods chained onto a call, lowercased, each with its literal string arguments.
     *
     * @return array<string, list<string>>
     */
    private function chainedMethods(Expr $expr): array
    {
        $methods = [];

        while ($expr instanceof MethodCall && $expr->name instanceof Identifier) {
            $methods[$expr->name->toLowerString()] = array_values(array_filter(array_map(
                fn (Node $arg): ?string => $arg instanceof Arg ? $this->literal($arg->value) : null,
                $expr->args,
            ), is_string(...)));
            $expr = $expr->var;
        }

        return $methods;
    }

    /**
     * @param  list<Stmt>  $statements
     * @param  list<string>  $describes
     * @param  list<Node>  $hooks
     * @param  bool  $staticDescribes  Whether every enclosing describe has a literal name.
     * @return list<DiscoveredTest>
     */
    private function collect(string $file, Suite $suite, array $statements, array $describes, array $hooks, bool $staticDescribes): array
    {
        $calls = $this->rootCalls($statements);

        foreach ($calls as [$statement, $name]) {
            if (in_array($name, self::HOOKS, true)) {
                $hooks[] = $statement;
            }
        }

        $tests = [];

        foreach ($calls as [$statement, $name, $call]) {
            if ($name === 'describe') {
                $description = $this->description($call);

                $tests = [...$tests, ...$this->collect(
                    $file,
                    $suite,
                    $this->closureStatements($call),
                    [...$describes, $description ?? $this->dynamicName($call)],
                    $hooks,
                    $staticDescribes && $description !== null,
                )];
            } elseif (isset(self::TEST_FUNCTIONS[$name]) && $call->args !== []) {
                $tests[] = $this->test($file, $suite, $describes, $staticDescribes, $name, $call, [$statement, ...$hooks]);
            }
        }

        return $tests;
    }

    /**
     * @param  list<string>  $describes
     * @param  list<Node>  $scope
     */
    private function test(string $file, Suite $suite, array $describes, bool $staticDescribes, string $function, FuncCall $call, array $scope): DiscoveredTest
    {
        $description = $this->description($call);

        return new DiscoveredTest(
            id: TestIdentifier::fromSource(
                $file,
                $describes,
                $description === null ? $this->dynamicName($call) : self::TEST_FUNCTIONS[$function].$description,
            ),
            file: $file,
            suite: $suite,
            line: $call->getStartLine(),
            hasStaticName: $staticDescribes && $description !== null,
            scope: $scope,
        );
    }

    /**
     * Top-level calls of each statement, as [statement, lowercased function name, call]:
     * `it('x', fn () => ...)->with([...])` yields its `it(...)` call.
     *
     * @param  list<Stmt>  $statements
     * @return list<array{Expression, string, FuncCall}>
     */
    private function rootCalls(array $statements): array
    {
        $calls = [];

        foreach ($statements as $statement) {
            if (! $statement instanceof Expression) {
                continue;
            }

            $expr = $statement->expr;

            while ($expr instanceof MethodCall || $expr instanceof NullsafeMethodCall) {
                $expr = $expr->var;
            }

            if ($expr instanceof FuncCall && $expr->name instanceof Name) {
                $calls[] = [$statement, strtolower($expr->name->getLast()), $expr];
            }
        }

        return $calls;
    }

    /**
     * @return list<Stmt>
     */
    private function closureStatements(FuncCall $call): array
    {
        $closure = $call->args[1] ?? null;

        return $closure instanceof Arg && $closure->value instanceof Closure ? $closure->value->stmts : [];
    }

    /**
     * The first argument when it is a string known without running the code.
     */
    private function description(FuncCall $call): ?string
    {
        $first = $call->args[0] ?? null;

        return $first instanceof Arg ? $this->literal($first->value) : null;
    }

    private function literal(Expr $expr): ?string
    {
        if ($expr instanceof String_) {
            return $expr->value;
        }

        if ($expr instanceof Concat) {
            $left = $this->literal($expr->left);
            $right = $this->literal($expr->right);

            return $left === null || $right === null ? null : $left.$right;
        }

        return null;
    }

    private function dynamicName(FuncCall $call): string
    {
        return '<dynamic name at line '.$call->getStartLine().'>';
    }
}
