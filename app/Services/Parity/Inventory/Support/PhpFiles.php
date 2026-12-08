<?php

namespace App\Services\Parity\Inventory\Support;

use PhpParser\Node;
use PhpParser\NodeFinder;
use PhpParser\NodeTraverser;
use PhpParser\NodeVisitor\NameResolver;
use PhpParser\NodeVisitor\ParentConnectingVisitor;
use PhpParser\Parser;
use PhpParser\ParserFactory;
use Symfony\Component\Finder\Finder;

/**
 * Parses PHP files into name-resolved ASTs (cached per file) for the
 * collectors that read code instead of running it.
 */
class PhpFiles
{
    private Parser $parser;

    private NodeFinder $finder;

    /** @var array<string, list<Node\Stmt>> */
    private array $parsed = [];

    public function __construct()
    {
        $this->parser = (new ParserFactory)->createForHostVersion();
        $this->finder = new NodeFinder;
    }

    /**
     * Absolute paths of the PHP files under the given repository-relative
     * directories whose code contains $needle (any file when null), sorted.
     * Filtering on the raw text first spares parsing files that can't match.
     *
     * @param  list<string>  $directories
     * @return list<string>
     */
    public function in(array $directories, ?string $needle = null): array
    {
        $paths = array_values(array_filter(array_map(base_path(...), $directories), is_dir(...)));

        if ($paths === []) {
            return [];
        }

        $files = [];

        $finder = Finder::create()->files()->in($paths)->name('*.php');

        foreach ($needle === null ? $finder : $finder->contains($needle) as $file) {
            $files[] = $file->getRealPath();
        }

        sort($files);

        return $files;
    }

    /**
     * @return list<Node\Stmt>
     */
    public function parse(string $file): array
    {
        return $this->parsed[$file] ??= $this->resolve($this->parser->parse((string) file_get_contents($file)) ?? []);
    }

    /**
     * Nodes of $file that are instances of $type.
     *
     * @template T of Node
     *
     * @param  class-string<T>  $type
     * @return list<T>
     */
    public function find(string $file, string $type): array
    {
        /** @var list<T> */
        return $this->finder->findInstanceOf($this->parse($file), $type);
    }

    /**
     * The method declared at $line of $file, if any.
     */
    public function method(string $file, int $line): ?Node\Stmt\ClassMethod
    {
        foreach ($this->find($file, Node\Stmt\ClassMethod::class) as $method) {
            if ($method->getStartLine() === $line) {
                return $method;
            }
        }

        return null;
    }

    /**
     * The closest ancestor of $node that is a $type, if any.
     *
     * @template T of Node
     *
     * @param  class-string<T>  $type
     * @return T|null
     */
    public function enclosing(Node $node, string $type): ?Node
    {
        for ($parent = $node->getAttribute('parent'); $parent instanceof Node; $parent = $parent->getAttribute('parent')) {
            if ($parent instanceof $type) {
                return $parent;
            }
        }

        return null;
    }

    /**
     * @param  list<Node\Stmt>  $ast
     * @return list<Node\Stmt>
     */
    private function resolve(array $ast): array
    {
        $traverser = new NodeTraverser(new NameResolver, new ParentConnectingVisitor);

        /** @var list<Node\Stmt> */
        return $traverser->traverse($ast);
    }
}
