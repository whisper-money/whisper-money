<?php

namespace App\Http\Controllers;

use App\Http\Requests\UpdateLoanDetailRequest;
use App\Jobs\GenerateHistoricalLoanBalancesJob;
use App\Models\Account;
use App\Services\LoanBalanceGeneratorService;
use Carbon\Carbon;
use Illuminate\Foundation\Auth\Access\AuthorizesRequests;
use Illuminate\Http\RedirectResponse;

class LoanDetailController extends Controller
{
    use AuthorizesRequests;

    /**
     * Update the loan detail for an account.
     *
     * Back to where it was sent from rather than to the loan's own page: a
     * mortgage is edited from its property's page, which has to stay open.
     */
    public function update(UpdateLoanDetailRequest $request, Account $account, LoanBalanceGeneratorService $loanBalanceGenerator): RedirectResponse
    {
        $this->authorize('update', $account);

        $loanDetail = $account->loanDetail;
        $data = $request->validated();

        if (! $loanDetail) {
            $required = ['annual_interest_rate', 'loan_term_months', 'start_date', 'original_amount'];
            $missing = array_filter($required, fn (string $field): bool => ! isset($data[$field]));

            if (! empty($missing)) {
                $errors = [];
                foreach ($missing as $field) {
                    $errors[$field] = __('This field is required.');
                }

                return back(fallback: route('accounts.show', $account))->withErrors($errors);
            }

            $loanDetail = $account->loanDetail()->create($data);

            $latestBalance = $account->balances()->orderByDesc('balance_date')->first();

            if ($latestBalance !== null) {
                $startDate = Carbon::parse($loanDetail->start_date);
                $twelveMonthsAgo = $account->ownerToday()->subMonths(12)->startOfMonth();
                $currentBalance = (int) $latestBalance->balance;

                $loanBalanceGenerator->generateHistoricalBalances(
                    $account,
                    (int) $loanDetail->original_amount,
                    $startDate,
                    $currentBalance,
                    from: $twelveMonthsAgo,
                );

                if ($startDate->isBefore($twelveMonthsAgo)) {
                    GenerateHistoricalLoanBalancesJob::dispatch(
                        $account,
                        (int) $loanDetail->original_amount,
                        $startDate,
                        $currentBalance,
                        $startDate,
                        $twelveMonthsAgo->copy()->subDay(),
                    );
                }
            }

            return back(fallback: route('accounts.show', $account));
        }

        $loanDetail->update($data);

        return back(fallback: route('accounts.show', $account));
    }
}
