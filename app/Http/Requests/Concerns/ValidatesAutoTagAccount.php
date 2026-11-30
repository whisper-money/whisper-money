<?php

namespace App\Http\Requests\Concerns;

use App\Enums\AccountType;
use App\Models\SavingsGoal;
use Closure;
use Illuminate\Foundation\Http\FormRequest;

/**
 * The savings account a goal's auto-tag rule may watch.
 *
 * @mixin FormRequest
 */
trait ValidatesAutoTagAccount
{
    use ValidatesUserOwnedResources;

    /**
     * Only a savings account: on any other type an incoming transfer counts
     * against the goal, not towards it. One of $spaceId, where the goal's rule
     * and label live. And one no other running goal already watches: rules
     * stop at the first match, so a second goal on the same account would
     * never see a transfer.
     *
     * @param  SavingsGoal|null  $except  the goal being changed, which may keep its own account
     * @return list<mixed>
     */
    protected function autoTagAccountRules(string $spaceId, ?SavingsGoal $except = null): array
    {
        return [
            'nullable',
            'uuid',
            $this->userOwnedAccountOfType(AccountType::Savings)->where('space_id', $spaceId),
            function (string $attribute, mixed $value, Closure $fail) use ($except): void {
                $owner = is_string($value) ? SavingsGoal::autoTaggingAccount($value, $except) : null;

                if ($owner !== null) {
                    $fail(__('This account already feeds “:goal”. Pick another one, or leave contributions to be linked by hand.', ['goal' => $owner->name]));
                }
            },
        ];
    }

    /**
     * @return array<string, string>
     */
    protected function autoTagAccountMessages(): array
    {
        return [
            'auto_tag_account_id.exists' => __('Pick one of your savings accounts.'),
        ];
    }
}
