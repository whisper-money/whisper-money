<?php

namespace App\Services\Widgets;

use App\Enums\WidgetOrigin;
use App\Models\Account;
use App\Models\Label;
use App\Models\User;
use App\Models\WidgetDefinition;
use App\Services\Widgets\Gateway\DashboardVariables;
use Carbon\CarbonImmutable;

/**
 * What the widget preview MCP App (App\Mcp\Resources\WidgetPreview) needs to
 * draw a widget as the dashboard would: its compiled module, its data
 * resolved through the gateway as the user for their current month (each
 * call's body, as the dashboard hands it over), its lazy calls read with the
 * manifest's own params (what useLazyWidgetData().load() answers in the
 * preview, whatever params it is given: the preview reads nothing on demand),
 * the calls the API refused,
 * and the user's currency, locale, chart colors, accounts, categories and
 * labels.
 *
 * The widget tools put it in their result's `_meta` under MetaKey
 * (resources/js/widgets/preview/main.tsx reads the same key), so the agent
 * never pays for the module and the data in its context.
 */
class WidgetPreviewPayload
{
    public const string MetaKey = 'whisper-money/widget-preview';

    /**
     * Past this much data the preview says so instead of carrying it: chat
     * clients cap what a tool result may hold.
     */
    private const int MaxDataBytes = 1_000_000;

    public function __construct(private WidgetDefinitionService $widgets) {}

    /**
     * @return array{widget_id: string, name: string, revision: int, js: string, size: array{width: string, height: string}, frame: 'card'|'none', data: array<string, mixed>|null, lazy_data: object|null, lazy_data_too_large: bool, data_too_large: bool, state: object, failures: list<array{key: string, status: int, message: string, lazy: bool}>, currency: string, locale: string, chart_color_scheme: string, accounts: array<string, array{type: string, bankName: string|null, bankLogo: string|null}>, categories: list<array<string, mixed>>, labels: list<array{id: string, name: string, color: string}>}
     */
    public function for(User $user, WidgetDefinition $widget): array
    {
        $variables = DashboardVariables::forMonthOf(CarbonImmutable::instance($user->localToday()));
        $answers = $this->widgets->data($user, [$widget], $variables, WidgetOrigin::Mcp)[$widget->id];
        $lazyAnswers = $this->widgets->lazyData($user, $widget, $variables, WidgetOrigin::Mcp);

        $data = array_map(fn (array $answer): mixed => $answer['body'], $answers);
        $lazyData = $this->bodies($lazyAnswers);
        $tooLarge = $this->tooLarge($data);
        $lazyTooLarge = $this->tooLarge($lazyData);
        $size = $widget->defaultSize();

        return [
            'widget_id' => $widget->id,
            'name' => $widget->name,
            'revision' => $widget->revision,
            'js' => $widget->compiled_js,
            'size' => ['width' => $size['width']->value, 'height' => $size['height']->value],
            'frame' => $widget->frame()->value,
            'data' => $tooLarge ? null : $data,
            'lazy_data' => $lazyTooLarge ? null : (object) $lazyData,
            'lazy_data_too_large' => $lazyTooLarge,
            'data_too_large' => $tooLarge,
            // Drawn as the user left it; the preview never writes it.
            'state' => (object) $widget->stateValues(),
            'failures' => [...$this->failures($answers, lazy: false), ...$this->failures($lazyAnswers, lazy: true)],
            'currency' => $user->currency_code ?? 'EUR',
            'locale' => $user->formatLocale(),
            'chart_color_scheme' => $user->setting?->chart_color_scheme->value ?? 'colorful',
            'accounts' => $user->accounts()->with('bank:id,name,logo')->get()
                ->mapWithKeys(fn (Account $account): array => [$account->id => [
                    'type' => $account->type->value,
                    'bankName' => $account->bank?->name,
                    'bankLogo' => $account->bank?->logo,
                ]])->all(),
            // What <TransactionList> draws a row's category circle and labels with.
            'categories' => $user->categories()->forDisplay()
                ->get(['id', 'name', 'icon', 'color', 'type', 'cashflow_direction', 'parent_id'])
                ->toArray(),
            'labels' => $user->labels()->orderBy('name')->get(['id', 'name', 'color'])
                ->map(fn (Label $label): array => ['id' => $label->id, 'name' => $label->name, 'color' => $label->color])
                ->all(),
        ];
    }

    /**
     * Past MaxDataBytes, the data and the lazy data each on its own: a large
     * lazy call never keeps the rest of the widget from drawing.
     *
     * @param  array<string, mixed>  $data
     */
    private function tooLarge(array $data): bool
    {
        return strlen((string) json_encode($data)) > self::MaxDataBytes;
    }

    /**
     * The body of each call that answered, by key: a refused one fails the
     * load() instead ({@see self::failures()}).
     *
     * @param  array<string, array{status: int, body: array<mixed>}>  $answers
     * @return array<string, mixed>
     */
    private function bodies(array $answers): array
    {
        return array_map(fn (array $answer): mixed => $answer['body'], array_filter($answers, fn (array $answer): bool => $answer['status'] < 400));
    }

    /**
     * The calls the API refused. The dashboard shows a refused call in the
     * widget's place instead of drawing it; a refused lazy call only fails
     * its load().
     *
     * @param  array<string, array{status: int, body: array<mixed>}>  $answers
     * @return list<array{key: string, status: int, message: string, lazy: bool}>
     */
    private function failures(array $answers, bool $lazy): array
    {
        $failures = [];

        foreach ($answers as $key => $answer) {
            if ($answer['status'] >= 400) {
                $message = $answer['body']['message'] ?? null;
                $failures[] = [
                    'key' => (string) $key,
                    'status' => $answer['status'],
                    'message' => is_string($message) ? $message : "The call failed with status {$answer['status']}.",
                    'lazy' => $lazy,
                ];
            }
        }

        return $failures;
    }
}
