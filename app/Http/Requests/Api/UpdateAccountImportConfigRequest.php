<?php

namespace App\Http\Requests\Api;

use App\Enums\BrokerImportKind;
use App\Enums\ImportConfigType;
use App\Models\Account;
use Illuminate\Contracts\Validation\ValidationRule;
use Illuminate\Foundation\Http\FormRequest;
use Illuminate\Validation\Rule;

class UpdateAccountImportConfigRequest extends FormRequest
{
    /**
     * Authorization is handled by the controller via the AccountPolicy.
     */
    public function authorize(): bool
    {
        return true;
    }

    /**
     * @return array<string, ValidationRule|array<mixed>|string>
     */
    public function rules(): array
    {
        return [
            'type' => ['required', Rule::enum(ImportConfigType::class)],
            'config' => ['required', 'array'],
            ...($this->input('type') === ImportConfigType::Broker->value
                ? $this->brokerRules()
                : $this->columnMappingRules()),
        ];
    }

    /**
     * @return array<string, ValidationRule|array<mixed>|string>
     */
    private function columnMappingRules(): array
    {
        return [
            'config.columnMapping' => ['required', 'array'],
            'config.dateFormat' => ['required', 'string', 'max:20'],
            // True while the saved mapping is the AI's suggestion, unchanged.
            'config.aiSuggested' => ['sometimes', 'boolean'],
        ];
    }

    /**
     * What a broker import remembers on the account its file went to, so
     * the next import of the same broker picks the same accounts.
     *
     * @return array<string, ValidationRule|array<mixed>|string>
     */
    private function brokerRules(): array
    {
        return [
            'config.broker' => ['required', Rule::enum(BrokerImportKind::class)],
            'config.portfolioAccountId' => [
                'sometimes',
                'nullable',
                'uuid',
                Rule::exists(Account::class, 'id')->where('user_id', $this->user()?->id),
            ],
            // MyInvestor's current account only: the 10-digit account number the file named.
            'config.accountNumber' => ['sometimes', 'nullable', 'string', 'regex:/^\d{10}$/'],
            // A MyInvestor fund only: its ISIN, from the file name.
            'config.isin' => ['sometimes', 'nullable', 'string', 'regex:/^[A-Z]{2}[A-Z0-9]{9}\d$/'],
            'config.lastImportedAt' => ['required', 'date'],
            'config.lastValueMinor' => ['sometimes', 'nullable', 'integer'],
            'config.lastValueDate' => ['sometimes', 'nullable', 'date_format:Y-m-d'],
            'config.lastInvestedMinor' => ['sometimes', 'nullable', 'integer'],
        ];
    }
}
