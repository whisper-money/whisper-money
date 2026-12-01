<?php

namespace App\Services\Widgets\Gateway;

use App\Enums\WidgetFrame;
use App\Enums\WidgetHeight;
use App\Services\Widgets\WidgetStateSchema;
use Illuminate\Support\Facades\Validator;
use Illuminate\Validation\Rule;
use Illuminate\Validation\ValidationException;
use Illuminate\Validation\Validator as ValidatorInstance;

/**
 * Checks a widget manifest before it is saved: its name, its size among the
 * fixed ones, its frame, that every data call reads a registered endpoint with the
 * parameters it takes and only the dashboard variables that exist, and the
 * state keys it declares ({@see WidgetStateSchema}). A lazy call's params
 * overridden at load time go through the same checks ({@see self::validateCall()}). The
 * messages are written for the agent that sent it, to fix and retry. The
 * parameter values themselves are validated when the gateway resolves them,
 * with the endpoint's own rules, since they may reference variables.
 *
 * @api called when a widget is saved, which arrives with the saved widgets
 */
class ManifestValidator
{
    private const array Widths = ['1/3', '1/2', '1/1'];

    /**
     * The most data calls one widget may declare.
     */
    private const int MaxCalls = 20;

    /**
     * Identifiers a widget cannot destructure from useWidgetData(), or that
     * would reach an object's prototype.
     */
    private const array ReservedKeys = ['__proto__', 'constructor', 'prototype', 'default', 'class', 'function', 'const', 'let', 'var', 'new', 'delete', 'this', 'return', 'import', 'export'];

    public function __construct(private EndpointRegistry $endpoints) {}

    /**
     * The manifest, once valid.
     *
     * @param  array<mixed>  $manifest
     * @return array{name: string, size: array{width: string, height: string, allowed_widths?: list<string>, allowed_heights?: list<string>}, frame?: 'card'|'none', data: array<string, array{endpoint: string, params?: array<string, mixed>, paginate?: 'all', lazy?: bool}>, state?: array<string, array{type: string, of?: string, default?: mixed}>}
     *
     * @throws ValidationException
     */
    public function validate(array $manifest): array
    {
        $heights = WidgetHeight::values();

        $validator = Validator::make($manifest, [
            'name' => ['required', 'string', 'max:80'],
            'size' => ['required', 'array:width,height,allowed_widths,allowed_heights'],
            'size.width' => ['required', Rule::in(self::Widths)],
            'size.height' => ['required', Rule::in($heights)],
            'size.allowed_widths' => ['sometimes', 'list', 'min:1'],
            'size.allowed_widths.*' => ['distinct', Rule::in(self::Widths)],
            'size.allowed_heights' => ['sometimes', 'list', 'min:1'],
            'size.allowed_heights.*' => ['distinct', Rule::in($heights)],
            'frame' => ['sometimes', Rule::enum(WidgetFrame::class)],
            'data' => ['required', 'array', 'min:1', 'max:'.self::MaxCalls],
            'data.*' => ['array:endpoint,params,paginate,lazy'],
            'data.*.endpoint' => ['required', 'string'],
            'data.*.params' => ['sometimes', 'array'],
            'data.*.paginate' => ['sometimes', Rule::in(['all'])],
            'data.*.lazy' => ['sometimes', 'boolean:strict'],
            'state' => ['sometimes', 'array', 'max:'.WidgetStateSchema::MaxKeys],
            'state.*' => ['array:type,of,default'],
            'state.*.type' => ['required', Rule::in(WidgetStateSchema::Types)],
            'state.*.of' => ['sometimes', Rule::in(WidgetStateSchema::ItemTypes)],
        ], [
            'size.array' => 'The size takes only width, height, allowed_widths and allowed_heights.',
            'size.width.in' => 'The size.width must be one of: '.implode(', ', self::Widths).'.',
            'size.height.in' => 'The size.height must be one of: '.implode(', ', $heights).'.',
            'size.allowed_widths.*.in' => 'Every allowed width must be one of: '.implode(', ', self::Widths).'.',
            'size.allowed_heights.*.in' => 'Every allowed height must be one of: '.implode(', ', $heights).'.',
            'frame.enum' => 'The frame must be "card" (the default) or "none".',
            'data.max' => 'A widget can declare at most :max data calls.',
            'data.*.array' => 'Each data call takes only endpoint, params, paginate and lazy.',
            'data.*.paginate.in' => 'The only paginate value is "all", which reads the whole list.',
            'data.*.lazy.boolean' => 'lazy must be true (the widget loads the call with useLazyWidgetData()) or false.',
            'state.max' => 'A widget can declare at most :max state keys.',
            'state.*.array' => 'Each state key takes only type, of and default.',
            'state.*.type.in' => 'A state type must be one of: '.implode(', ', WidgetStateSchema::Types).'.',
            'state.*.of.in' => 'A state "of" must be one of: '.implode(', ', WidgetStateSchema::ItemTypes).'.',
        ]);

        $validator->after(function (ValidatorInstance $validator) use ($manifest): void {
            if ($validator->errors()->isNotEmpty()) {
                return;
            }

            $this->checkSize($validator, $manifest['size']);

            foreach ($manifest['data'] as $key => $call) {
                $this->checkCall($validator, (string) $key, $call);
            }

            $this->checkState($validator, $manifest['state'] ?? []);
        });

        /** @var array{name: string, size: array{width: string, height: string, allowed_widths?: list<string>, allowed_heights?: list<string>}, frame?: 'card'|'none', data: array<string, array{endpoint: string, params?: array<string, mixed>, paginate?: 'all', lazy?: bool}>, state?: array<string, array{type: string, of?: string, default?: mixed}>} */
        return $validator->validate();
    }

    /**
     * One data call, checked as a manifest's would be: the params of a lazy
     * call once the widget's overrides are merged over the manifest's, so it
     * reads nothing a manifest could not declare.
     *
     * @param  array{endpoint: string, params?: array<string, mixed>, paginate?: 'all', lazy?: bool}  $call
     *
     * @throws ValidationException
     */
    public function validateCall(string $key, array $call): void
    {
        $validator = Validator::make([], []);
        $validator->after(fn (ValidatorInstance $validator) => $this->checkCall($validator, $key, $call));
        $validator->validate();
    }

    /**
     * @param  array<string, mixed>  $size
     */
    private function checkSize(ValidatorInstance $validator, array $size): void
    {
        foreach (['width' => 'allowed_widths', 'height' => 'allowed_heights'] as $dimension => $allowed) {
            if (isset($size[$allowed]) && ! in_array($size[$dimension], $size[$allowed], true)) {
                $validator->errors()->add("size.{$allowed}", "The size.{$allowed} must include the widget's own {$dimension}, {$size[$dimension]}.");
            }
        }
    }

    /**
     * @param  array<string, mixed>  $call
     */
    private function checkCall(ValidatorInstance $validator, string $key, array $call): void
    {
        if (! $this->isIdentifier($key)) {
            $validator->errors()->add("data.{$key}", "The data key \"{$key}\" must be a JavaScript identifier that is not a reserved word, such as \"spending\": the widget reads it from useWidgetData().");
        }

        $endpoint = $this->endpoint($validator, $key, $call['endpoint']);

        if ($endpoint === null) {
            return;
        }

        $params = $call['params'] ?? [];

        if (($call['paginate'] ?? null) === 'all') {
            $this->checkReadAll($validator, $key, $endpoint, $params);
        }

        foreach ($endpoint->pathParameters() as $name) {
            if (! array_key_exists($name, $params)) {
                $validator->errors()->add("data.{$key}.params", "{$endpoint->name()} needs params.{$name}, the id in its path.");
            }
        }

        $this->checkParams($validator, $key, $endpoint, $params);
    }

    private function isIdentifier(string $key): bool
    {
        return preg_match('/^[A-Za-z_$][A-Za-z0-9_$]*$/', $key) === 1 && ! in_array($key, self::ReservedKeys, true);
    }

    /**
     * Each state key an identifier, `of` exactly where the type holds items,
     * and the defaults of the right type and small enough to keep.
     *
     * @param  array<string|int, array{type: string, of?: string, default?: mixed}>  $state
     */
    private function checkState(ValidatorInstance $validator, array $state): void
    {
        $defaults = [];

        foreach ($state as $key => $declaration) {
            $key = (string) $key;
            $field = "state.{$key}";

            if (! $this->isIdentifier($key)) {
                $validator->errors()->add($field, "The state key \"{$key}\" must be a JavaScript identifier that is not a reserved word, such as \"skippedMonths\".");
            }

            $holdsItems = in_array($declaration['type'], ['array', 'record'], true);

            if ($holdsItems !== isset($declaration['of'])) {
                $validator->errors()->add("{$field}.of", $holdsItems
                    ? "A state key of type {$declaration['type']} needs \"of\", the type of its items: one of ".implode(', ', WidgetStateSchema::ItemTypes).'.'
                    : "Only array and record state keys take \"of\"; {$declaration['type']} does not.");

                continue;
            }

            $default = WidgetStateSchema::defaultOf($declaration);
            $error = WidgetStateSchema::valueError($declaration, $default);

            if ($error !== null) {
                $validator->errors()->add("{$field}.default", "The default does not fit its type. {$error}");
            }

            $defaults[$key] = $default;
        }

        if (WidgetStateSchema::bytes($defaults) > WidgetStateSchema::MaxBytes) {
            $validator->errors()->add('state', 'The state defaults weigh more than '.number_format(WidgetStateSchema::MaxBytes).' bytes of JSON together, the most a widget may keep.');
        }
    }

    private function endpoint(ValidatorInstance $validator, string $key, string $name): ?Endpoint
    {
        $field = "data.{$key}.endpoint";

        if (preg_match('#^([A-Za-z]+) (/\S*)$#', $name, $match) !== 1) {
            $validator->errors()->add($field, "The endpoint \"{$name}\" must be a method and a path, such as \"GET /transactions\".");

            return null;
        }

        if (strtoupper($match[1]) !== 'GET') {
            $validator->errors()->add($field, "Widgets only read data: {$match[1]} is not allowed, only GET endpoints are.");

            return null;
        }

        $endpoint = $this->endpoints->find('GET '.$match[2]);

        if ($endpoint === null) {
            $validator->errors()->add($field, "GET {$match[2]} is not available to widgets. Use one of: ".implode(', ', array_keys($this->endpoints->all())).'.');
        }

        return $endpoint;
    }

    /**
     * @param  array<string, mixed>  $params
     */
    private function checkReadAll(ValidatorInstance $validator, string $key, Endpoint $endpoint, array $params): void
    {
        if (! $endpoint->listable) {
            $validator->errors()->add("data.{$key}.paginate", "{$endpoint->name()} is not a paginated list, so it takes no paginate.");

            return;
        }

        foreach (array_intersect(Endpoint::CursorParameters, array_keys($params)) as $name) {
            $validator->errors()->add("data.{$key}.params.{$name}", "paginate \"all\" reads the whole list, so it takes no {$name}.");
        }
    }

    /**
     * @param  array<string, mixed>  $params
     */
    private function checkParams(ValidatorInstance $validator, string $key, Endpoint $endpoint, array $params): void
    {
        $accepted = $endpoint->parameters();

        foreach ($params as $name => $value) {
            $field = "data.{$key}.params.{$name}";
            $kind = $accepted[$name] ?? null;

            if ($kind === null) {
                $takes = $accepted === [] ? 'It takes none.' : 'It takes: '.implode(', ', array_keys($accepted)).'.';
                $validator->errors()->add($field, "{$endpoint->name()} has no parameter \"{$name}\". {$takes}");

                continue;
            }

            if (! $this->hasKind($value, $kind)) {
                $validator->errors()->add($field, $kind === 'list'
                    ? "The {$name} parameter must be a list of strings or numbers, or a single string."
                    : "The {$name} parameter must be a string, a number or a boolean.");

                continue;
            }

            $this->checkVariables($validator, $field, $value);
        }
    }

    private function hasKind(mixed $value, string $kind): bool
    {
        if (is_scalar($value)) {
            return $kind === 'value' || is_string($value);
        }

        return $kind === 'list' && is_array($value) && array_is_list($value)
            && collect($value)->every(fn (mixed $item): bool => is_string($item) || is_int($item) || is_float($item));
    }

    private function checkVariables(ValidatorInstance $validator, string $field, mixed $value): void
    {
        foreach ((array) $value as $item) {
            foreach (DashboardVariables::referencedIn((string) $item) as $variable) {
                if (! in_array($variable, DashboardVariables::Names, true)) {
                    $known = implode(', ', array_map(fn (string $name): string => '{{'.$name.'}}', DashboardVariables::Names));
                    $validator->errors()->add($field, "{{{$variable}}} is not a dashboard variable. The variables are: {$known}.");
                }
            }
        }
    }
}
