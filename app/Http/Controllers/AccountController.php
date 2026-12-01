<?php

namespace App\Http\Controllers;

use App\Actions\SetAccountArchived;
use App\Enums\AccountType;
use App\Http\Requests\ArchiveAccountRequest;
use App\Http\Requests\ReorderAccountsRequest;
use App\Http\Requests\UpdateAccountVisibilityRequest;
use App\Models\Account;
use App\Models\AccountBalance;
use App\Models\LoanDetail;
use App\Models\Transaction;
use App\Services\AccountMetricsService;
use App\Services\CreditCards\CreditCardStatementService;
use App\Services\LoanAmortizationService;
use Carbon\Carbon;
use Illuminate\Foundation\Auth\Access\AuthorizesRequests;
use Illuminate\Http\RedirectResponse;
use Illuminate\Http\Request;
use Inertia\Inertia;
use Inertia\Response;

class AccountController extends Controller
{
    use AuthorizesRequests;

    public function __construct(
        private AccountMetricsService $accountMetricsService,
        private LoanAmortizationService $loanAmortizationService,
        private CreditCardStatementService $creditCardStatementService,
    ) {}

    public function index(Request $request): Response
    {
        $user = $request->user();

        $accounts = Account::query()
            ->where('user_id', $user->id)
            ->notArchived()
            ->with(['bank', 'realEstateDetail:id,account_id,linked_loan_account_id'])
            ->orderBy('position')
            ->orderBy('name')
            ->get();

        // The real estate detail is loaded only to feed the linked_loan_account_id
        // accessor; it should not be serialized as a nested relation here.
        $accounts->makeHidden('realEstateDetail');

        return Inertia::render('Accounts/Index', [
            'accounts' => $accounts,
            // Listed apart, below the live ones, so they can be brought back;
            // they stay out of the list, the order, the metrics and the totals.
            'archivedAccounts' => Account::query()
                ->where('user_id', $user->id)
                ->archived()
                ->with('bank')
                ->orderByDesc('archived_at')
                ->orderBy('name')
                ->get()
                ->map(fn (Account $account): array => $account->only(['id', 'name', 'type', 'currency_code', 'archived_at', 'bank'])),
            'accountMetrics' => Inertia::defer(fn () => $this->accountMetricsService->getAccountMetrics($user->currency_code, $accounts, $user->localToday())),
            // A credit card shows what is in use of it instead of a balance.
            'creditCardUsage' => Inertia::defer(fn () => $this->creditCardStatementService->usageByAccount($accounts, $user)),
        ]);
    }

    public function reorder(ReorderAccountsRequest $request): RedirectResponse
    {
        // ponytail: one update per account; fine for the handful of accounts a
        // user has. Switch to a single CASE update if that ever grows large.
        foreach (array_values($request->validated('ids')) as $position => $id) {
            Account::query()
                ->whereKey($id)
                ->where('user_id', $request->user()->id)
                ->update(['position' => $position]);
        }

        return back();
    }

    public function updateVisibility(UpdateAccountVisibilityRequest $request, Account $account): RedirectResponse
    {
        $account->update(['hidden_on_dashboard' => $request->validated('hidden')]);

        return back();
    }

    public function updateArchived(ArchiveAccountRequest $request, Account $account, SetAccountArchived $setAccountArchived): RedirectResponse
    {
        $setAccountArchived->handle($account, $request->boolean('archived'));

        return back();
    }

    public function show(Request $request, Account $account): Response
    {
        $this->authorize('view', $account);

        $account->load('bank');

        $data = $account->toArray();
        $today = $request->user()->localToday();

        if ($account->type === AccountType::RealEstate) {
            $account->load('realEstateDetail.linkedLoanAccount.bank');
            $realEstateDetail = $account->realEstateDetail;

            if ($realEstateDetail) {
                $linkedLoan = $realEstateDetail->linkedLoanAccount;

                $data['real_estate_detail'] = [
                    ...$realEstateDetail->toArray(),
                    'linked_loan_account' => $linkedLoan?->toArray(),
                ];

                // Include current balances for equity calculation
                if ($linkedLoan) {
                    $data['real_estate_detail']['current_loan_balance'] = $this->latestBalance($linkedLoan->id, $today);

                    // Include linked loan account at top level for header actions
                    $data['linked_loan_account'] = $linkedLoan->toArray();

                    $linkedLoan->load('loanDetail');

                    if ($linkedLoan->loanDetail) {
                        $data['loan_detail'] = $this->loanDetailData($linkedLoan->loanDetail, $linkedLoan, $today);
                    }
                }

                $data['real_estate_detail']['current_market_value'] = $this->latestBalance($account->id, $today);
            }

            // Provide available loan accounts for linking, with their terms so
            // the edit dialog shows a loan's as soon as it is picked.
            $data['available_loan_accounts'] = $request->user()
                ->accounts()
                ->notArchived()
                ->where('type', AccountType::Loan->value)
                ->with(['bank', 'loanDetail'])
                ->get();
        }

        if ($account->type === AccountType::Loan) {
            $account->load('loanDetail');

            if ($account->loanDetail) {
                $data['loan_detail'] = $this->loanDetailData($account->loanDetail, $account, $today);
            }
        }

        $data = [...$data, ...$this->creditCardStatementService->presentFor($account, $request->user())];

        return Inertia::render('Accounts/Show', [
            'account' => $data,
            // Deferred so the page shell paints without blocking on the ledger
            // query/serialization. It stays the whole set because search and
            // filtering run client-side over decrypted rows. ponytail: window it
            // server-side only if one account's history gets big enough that the
            // transfer itself hurts.
            'transactions' => $account->type->hasTransactionLedger()
                ? Inertia::defer(fn () => tap(
                    $account->transactions()
                        ->with(['category', 'labels'])
                        ->orderBy('transaction_date', 'desc')
                        ->orderBy('id', 'desc')
                        ->get(),
                    fn ($transactions) => Transaction::loadSplitSiblings($transactions)
                ))
                : [],
        ]);
    }

    /**
     * Build the loan detail payload, augmenting the model with the computed
     * amortization figures that depend on the account's latest balance. The
     * months left count from the owner's $today, not the server's UTC date.
     *
     * @return array<string, mixed>
     */
    private function loanDetailData(LoanDetail $loanDetail, Account $account, Carbon $today): array
    {
        $remainingMonths = $this->loanAmortizationService->calculateRemainingMonths($loanDetail, $today);

        $lastBalance = AccountBalance::query()
            ->where('account_id', $account->id)
            ->orderBy('balance_date', 'desc')
            ->value('balance');

        $monthlyPayment = $this->loanAmortizationService->calculateMonthlyPayment(
            $lastBalance ?? $loanDetail->original_amount,
            (float) $loanDetail->annual_interest_rate,
            $lastBalance ? $remainingMonths : $loanDetail->loan_term_months,
        );

        return [
            ...$loanDetail->toArray(),
            'monthly_payment' => $monthlyPayment,
            'remaining_months' => $remainingMonths,
        ];
    }

    /**
     * The most recent balance for an account on or before the owner's $today.
     * The monthly balance jobs write the 1st at 00:00 UTC, which is still the
     * 31st for an American user: the server's date would read it a few hours early.
     */
    private function latestBalance(string $accountId, Carbon $today): int
    {
        return AccountBalance::query()
            ->where('account_id', $accountId)
            ->where('balance_date', '<=', $today->toDateString())
            ->orderByDesc('balance_date')
            ->value('balance') ?? 0;
    }
}
