<?php

namespace App\Http\Requests;

use App\Http\Requests\Concerns\NamesSavingsGoalAttributes;
use App\Http\Requests\Concerns\ValidatesAutoTagAccount;
use App\Models\SavingsGoal;
use Illuminate\Contracts\Validation\ValidationRule;
use Illuminate\Foundation\Http\FormRequest;

/**
 * How a one-off goal counts what is saved: the growth of a savings account
 * from now on, or, with no account, the transactions tagged with its label.
 */
class UpdateSavingsGoalCountingRequest extends FormRequest
{
    use NamesSavingsGoalAttributes, ValidatesAutoTagAccount;

    /**
     * Only a running one-off goal: a monthly goal picks its account when it is
     * created, and an archived goal is frozen.
     */
    public function authorize(): bool
    {
        $goal = $this->goal();

        return $this->user()->can('update', $goal) && ! $goal->isMonthly() && ! $goal->isArchived();
    }

    /**
     * @return array<string, ValidationRule|array<mixed>|string>
     */
    public function rules(): array
    {
        $goal = $this->goal();

        return [
            'auto_tag_account_id' => $this->autoTagAccountRules($goal->space_id, except: $goal),
            'count_current_balance' => ['sometimes', 'boolean'],
        ];
    }

    /**
     * @return array<string, string>
     */
    public function messages(): array
    {
        return $this->autoTagAccountMessages();
    }

    public function goal(): SavingsGoal
    {
        /** @var SavingsGoal */
        return $this->route('savingsGoal');
    }
}
