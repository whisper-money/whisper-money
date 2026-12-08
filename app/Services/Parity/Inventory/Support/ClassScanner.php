<?php

namespace App\Services\Parity\Inventory\Support;

use Illuminate\Support\Str;
use ReflectionClass;
use Symfony\Component\Finder\Finder;

/**
 * Lists the classes declared under a directory of `app/`, mapped to their
 * PSR-4 names, sorted so every run sees them in the same order.
 */
class ClassScanner
{
    /**
     * @return list<ReflectionClass<object>> every class, interface, trait and enum
     */
    public function all(string $directory): array
    {
        $path = app_path($directory);

        if (! is_dir($path)) {
            return [];
        }

        $classes = [];

        foreach (Finder::create()->files()->in($path)->name('*.php')->sortByName() as $file) {
            $name = $this->className($file->getRealPath());

            if ($this->exists($name)) {
                $classes[] = new ReflectionClass($name);
            }
        }

        usort($classes, fn (ReflectionClass $a, ReflectionClass $b): int => strcmp($a->getName(), $b->getName()));

        return $classes;
    }

    private function className(string $file): string
    {
        $relative = Str::after($file, rtrim(app_path(), '/').'/');

        return app()->getNamespace().str_replace(['/', '.php'], ['\\', ''], $relative);
    }

    private function exists(string $name): bool
    {
        return class_exists($name) || interface_exists($name) || trait_exists($name) || enum_exists($name);
    }
}
