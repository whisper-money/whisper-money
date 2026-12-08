<?php

namespace App\Services\Parity\Inventory\Collectors;

use Illuminate\Database\Eloquent\Model;
use Illuminate\Support\Facades\Gate;
use ReflectionClass;
use ReflectionMethod;

/**
 * Every policy under `app/Policies`, with the models the Gate resolves it for
 * (registered or discovered by name) and its abilities: the public methods it
 * declares.
 */
class PolicyCollector extends ClassCollector
{
    private const array NOT_ABILITIES = ['before', 'after'];

    /** @var array<string, list<string>>|null policy class => models */
    private ?array $models = null;

    public function kind(): string
    {
        return 'policy';
    }

    protected function directory(): string
    {
        return 'Policies';
    }

    protected function signature(ReflectionClass $class): array
    {
        $abilities = collect($class->getMethods(ReflectionMethod::IS_PUBLIC))
            ->filter(fn (ReflectionMethod $method): bool => $method->getDeclaringClass()->getName() === $class->getName()
                && ! $method->isStatic()
                && ! str_starts_with($method->getName(), '__')
                && ! in_array($method->getName(), self::NOT_ABILITIES, true))
            ->map(fn (ReflectionMethod $method): string => $method->getName())
            ->sort()
            ->values()
            ->all();

        return [
            'models' => $this->models()[$class->getName()] ?? [],
            'abilities' => $abilities,
        ];
    }

    /**
     * @return array<string, list<string>>
     */
    private function models(): array
    {
        if ($this->models !== null) {
            return $this->models;
        }

        $this->models = [];

        foreach ($this->classes->all('Models') as $model) {
            $policy = $model->isSubclassOf(Model::class) && $model->isInstantiable() ? Gate::getPolicyFor($model->getName()) : null;

            if ($policy !== null) {
                $this->models[$policy::class][] = $model->getName();
            }
        }

        return $this->models;
    }
}
