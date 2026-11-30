<?php

namespace App\Http\Requests\Api;

use App\Models\Category;
use App\Services\PeriodComparator;
use Illuminate\Contracts\Validation\ValidationRule;
use Illuminate\Foundation\Http\FormRequest;
use Illuminate\Validation\Rule;

class CashflowCategoryComparisonRequest extends FormRequest
{
    /**
     * @return array<string, ValidationRule|array<mixed>|string>
     */
    public function rules(): array
    {
        return [
            ...PeriodComparator::rules(),
            'category_id' => [
                'required',
                'uuid',
                Rule::exists('categories', 'id')->where('user_id', $this->user()->id)->whereNull('deleted_at'),
            ],
        ];
    }

    public function category(): Category
    {
        return Category::query()
            ->where('user_id', $this->user()->id)
            ->findOrFail($this->validated('category_id'));
    }
}
