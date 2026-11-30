<?php

namespace App\Http\Requests;

use App\Enums\SavingsGoalKind;
use App\Http\Requests\Concerns\NamesSavingsGoalAttributes;
use App\Http\Requests\Concerns\ValidatesAutoTagAccount;
use App\Http\Requests\Concerns\ValidatesMonthlySavingsTarget;
use App\Http\Requests\Concerns\ValidatesOneOffSavingsTarget;
use App\Http\Requests\Concerns\ValidatesSavingsGoalName;
use Illuminate\Contracts\Validation\ValidationRule;
use Illuminate\Foundation\Http\FormRequest;
use Illuminate\Validation\Rule;

class StoreSavingsGoalRequest extends FormRequest
{
    use NamesSavingsGoalAttributes, ValidatesAutoTagAccount, ValidatesMonthlySavingsTarget, ValidatesOneOffSavingsTarget, ValidatesSavingsGoalName;

    public function authorize(): bool
    {
        return true;
    }

    /**
     * @return array<string, ValidationRule|array<mixed>|string>
     */
    public function rules(): array
    {
        $rules = [
            'name' => $this->savingsGoalNameRules((string) auth()->id(), creating: true),
            'kind' => ['sometimes', Rule::enum(SavingsGoalKind::class)],
        ];

        $spaceId = $this->user()->activeSpace()->id;

        if ($this->isMonthly()) {
            return [
                ...$rules,
                ...$this->monthlyTargetRules(creating: true),
                'auto_tag' => ['sometimes', 'boolean'],
                // Asked for, the rule needs an account: never create the goal
                // without the rule the user ticked.
                'auto_tag_account_id' => ['required_if_accepted:auto_tag', ...$this->autoTagAccountRules($spaceId)],
            ];
        }

        return [
            ...$rules,
            ...$this->oneOffTargetRules(creating: true),
            // How a one-off goal counts what is saved: the growth of a savings
            // account from now on, or, without one, the transactions tagged
            // with its label.
            'auto_tag_account_id' => $this->autoTagAccountRules($spaceId),
            'count_current_balance' => ['sometimes', 'boolean'],
        ];
    }

    public function isMonthly(): bool
    {
        return $this->input('kind') === SavingsGoalKind::Monthly->value;
    }

    /**
     * @return array<string, string>
     */
    public function messages(): array
    {
        return [
            ...$this->amountBoundMessages(),
            'name.unique' => __('You already have a label or goal with this name.'),
            ...$this->autoTagAccountMessages(),
            'auto_tag_account_id.required_if_accepted' => __('Pick a savings account to tag contributions from, or untick automatic tagging.'),
            'target_date.date_format' => __('Please enter a valid target date.'),
        ];
    }
}
