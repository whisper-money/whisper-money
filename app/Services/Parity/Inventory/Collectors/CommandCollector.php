<?php

namespace App\Services\Parity\Inventory\Collectors;

use App\Services\Parity\Inventory\InventoryItem;
use App\Services\Parity\Inventory\Support\SourceLocator;
use Illuminate\Console\Command;
use Illuminate\Contracts\Console\Kernel;
use ReflectionClass;
use Symfony\Component\Console\Input\InputArgument;
use Symfony\Component\Console\Input\InputOption;

/**
 * Every Artisan command the app defines (classes under `app/`), with its
 * arguments and options. The options every command gets from the console
 * application (`--help`, `--env`…) are left out.
 */
class CommandCollector implements Collector
{
    private const array GLOBAL_OPTIONS = ['help', 'quiet', 'silent', 'verbose', 'version', 'ansi', 'no-interaction', 'env'];

    public function __construct(
        private Kernel $artisan,
        private SourceLocator $sources,
    ) {}

    public function kind(): string
    {
        return 'command';
    }

    public function collect(): iterable
    {
        foreach ($this->artisan->all() as $name => $command) {
            $class = new ReflectionClass($command);

            if (! $command instanceof Command || $this->sources->package((string) $class->getFileName()) !== null || $name !== $command->getName()) {
                continue;
            }

            $definition = $command->getDefinition();

            yield InventoryItem::make($this->kind(), $name, $this->sources->of($class), [
                'class' => $class->getName(),
                'arguments' => array_values(array_map(
                    fn (InputArgument $argument): string => $this->argument($argument),
                    array_filter($definition->getArguments(), fn (InputArgument $argument): bool => $argument->getName() !== 'command'),
                )),
                'options' => array_values(array_map(
                    fn (InputOption $option): string => $this->option($option),
                    array_filter($definition->getOptions(), fn (InputOption $option): bool => ! in_array($option->getName(), self::GLOBAL_OPTIONS, true)),
                )),
                'aliases' => $command->getAliases(),
            ]);
        }
    }

    private function argument(InputArgument $argument): string
    {
        return $argument->getName().($argument->isArray() ? '*' : '').($argument->isRequired() ? '' : '?');
    }

    private function option(InputOption $option): string
    {
        return '--'.$option->getName().($option->acceptValue() ? '=' : '').($option->isArray() ? '*' : '');
    }
}
