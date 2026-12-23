<?php

namespace App\Http\Requests\OpenBanking;

use App\Http\Requests\Concerns\ValidatesUserOwnedResources;
use App\Models\BankingConnection;
use App\Services\Banking\EnableBankingSessionAccounts;
use Illuminate\Foundation\Http\FormRequest;
use Illuminate\Support\Facades\Log;
use Illuminate\Validation\Validator;

class MapConnectionAccountRequest extends FormRequest
{
    use ValidatesUserOwnedResources;

    public function authorize(): bool
    {
        return $this->route('connection')->user_id === $this->user()->id;
    }

    /**
     * @return array<string, array<mixed>>
     */
    public function rules(): array
    {
        return [
            'bank_account_uid' => ['required', 'string', 'max:255'],
            'action' => ['required', 'in:create,link'],
            'existing_account_id' => [
                'nullable',
                'uuid',
                'required_if:action,link',
                $this->userOwned('accounts'),
            ],
            'currency' => ['nullable', 'string', 'size:3'],
            'name' => ['nullable', 'string', 'max:255'],
            'iban' => ['nullable', 'string', 'max:34'],
        ];
    }

    /**
     * Only accept a bank account the connection already syncs (moving it to
     * another account) or one its current bank session covers.
     *
     * @return array<int, callable(Validator): void>
     */
    public function after(EnableBankingSessionAccounts $sessionAccounts): array
    {
        return [
            function (Validator $validator) use ($sessionAccounts): void {
                if ($validator->errors()->isNotEmpty()) {
                    return;
                }

                $error = $this->bankAccountError($this->route('connection'), $this->string('bank_account_uid')->toString(), $sessionAccounts);

                if ($error !== null) {
                    $validator->errors()->add('bank_account_uid', $error);
                }
            },
        ];
    }

    private function bankAccountError(BankingConnection $connection, string $uid, EnableBankingSessionAccounts $sessionAccounts): ?string
    {
        if ($connection->accounts()->where('external_account_id', $uid)->exists()) {
            return null;
        }

        if (! $connection->isEnableBanking() || ! $connection->session_id) {
            return __('This bank account is not part of this connection.');
        }

        if (! $connection->isActive()) {
            return __('Reconnect this bank to add accounts from it.');
        }

        try {
            $sessionUids = $sessionAccounts->uids($connection);
        } catch (\Throwable $e) {
            Log::warning('Failed to read EnableBanking session accounts while mapping', [
                'connection_id' => $connection->id,
                'error' => $e->getMessage(),
            ]);

            return __('We could not check this account with your bank right now. Please try again in a few minutes.');
        }

        return in_array($uid, $sessionUids, true)
            ? null
            : __('This bank account is not part of this connection.');
    }
}
