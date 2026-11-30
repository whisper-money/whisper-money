<?php

namespace App\Http\Controllers\Settings;

use App\Http\Controllers\Controller;
use App\Http\Requests\Settings\StoreAccountRequest;
use App\Http\Requests\Settings\UpdateAccountRequest;
use App\Models\Account;
use App\Models\User;
use App\Services\AccountWriteService;
use Illuminate\Foundation\Auth\Access\AuthorizesRequests;
use Illuminate\Http\JsonResponse;
use Illuminate\Http\RedirectResponse;
use Illuminate\Support\Facades\Auth;

class AccountController extends Controller
{
    use AuthorizesRequests;

    /**
     * Store a newly created account.
     */
    public function store(StoreAccountRequest $request, AccountWriteService $accountWriter): RedirectResponse|JsonResponse
    {
        /** @var User $user */
        $user = Auth::user();

        $account = $accountWriter->create($user, $request->validated());

        if ($request->wantsJson()) {
            return response()->json($account, 201);
        }

        return redirect(url()->previousPath());
    }

    /**
     * Update the specified account.
     */
    public function update(UpdateAccountRequest $request, Account $account, AccountWriteService $accountWriter): RedirectResponse
    {
        $this->authorize('update', $account);

        $missingLoanFields = $accountWriter->update($account, $request->validated());

        if ($missingLoanFields !== []) {
            return back()->withErrors(
                array_fill_keys($missingLoanFields, __('This field is required.')),
            );
        }

        return back();
    }

    /**
     * Hard delete the specified account and cascade delete all transactions.
     *
     * A connected account has to be archived first: archiving detaches it from
     * the bank and revokes the connection when it was the last account on it,
     * which deleting does not do. Both menus hide the option, so this only
     * catches a stale page or a hand-made request.
     */
    public function destroy(Account $account): RedirectResponse
    {
        $this->authorize('delete', $account);

        abort_if($account->isConnected(), 403, __('Archive this account first: it is still connected to your bank.'));

        $account->transactions()->delete();
        $account->delete();

        return to_route('accounts.list');
    }
}
