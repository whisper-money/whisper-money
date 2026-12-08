<?php

namespace App\Services\Parity\Inventory\Collectors;

use ErrorException;
use Illuminate\Foundation\Http\FormRequest;
use ReflectionClass;
use Throwable;

/**
 * Every form request under `app/Http/Requests`, with the keys its `rules()`
 * validates. Rules are read by calling `rules()` on a bare request, which also
 * sees the keys built by helpers, merged with the keys read from the method's
 * code, which also sees the branches that need a user or route a bare request
 * doesn't have.
 */
class FormRequestCollector extends ArrayShapeCollector
{
    public function kind(): string
    {
        return 'form-request';
    }

    protected function directory(): string
    {
        return 'Http/Requests';
    }

    protected function parent(): string
    {
        return FormRequest::class;
    }

    protected function method(): string
    {
        return 'rules';
    }

    protected function label(): string
    {
        return 'rules';
    }

    protected function signature(ReflectionClass $class): array
    {
        $static = parent::signature($class)['rules'];
        $runtime = $this->runtimeRules($class);

        if ($static === null && $runtime === null) {
            return ['rules' => null];
        }

        $rules = array_values(array_unique([...$static ?? [], ...$runtime ?? []]));
        sort($rules);

        return ['rules' => $rules];
    }

    /**
     * @param  ReflectionClass<object>  $class
     * @return list<string>|null
     */
    private function runtimeRules(ReflectionClass $class): ?array
    {
        // A warning (reading a property of the missing user) means a partial
        // answer: treat it as a failure, the same in the console and in tests.
        set_error_handler(fn (int $severity, string $message): never => throw new ErrorException($message, 0, $severity));

        try {
            /** @var FormRequest $request */
            $request = $class->newInstance();
            $request->setContainer(app());

            return array_map(strval(...), array_keys((array) app()->call([$request, 'rules'])));
        } catch (Throwable) {
            return null;
        } finally {
            restore_error_handler();
        }
    }
}
