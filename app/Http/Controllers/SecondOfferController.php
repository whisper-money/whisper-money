<?php

namespace App\Http\Controllers;

use App\Models\Transaction;
use Illuminate\Http\JsonResponse;
use Illuminate\Http\Request;
use Illuminate\Http\Response;

/**
 * The second Pro offer: the row a free user meets on the transactions list
 * once they have categorized a few movements by hand.
 */
class SecondOfferController extends Controller
{
    /**
     * Records that the offer was shown, so it is shown once and never again.
     *
     * Stamped by the row on its first impression rather than when the shared
     * prop is computed: a prop resolved for a request that never painted (a
     * redirect, a partial reload) must not use up the one chance to show it.
     * Kept on the user so seeing it on the laptop also counts on the phone.
     */
    public function shown(Request $request): Response
    {
        $request->user()->markSecondOfferShown();

        return response()->noContent();
    }

    /**
     * What the offer argues with: how many of the user's movements still have
     * no category, and the three latest of them to show by name. Asked only
     * when the row is about to appear, so no other request pays for the
     * queries, and read then so the count already reflects the movements the
     * user just categorized.
     */
    public function backlog(Request $request): JsonResponse
    {
        $user = $request->user();

        abort_unless($user->isEligibleForSecondOffer(), 404);

        $uncategorized = fn () => $user->transactions()->pendingAiCategorization();

        return response()->json([
            'count' => $uncategorized()->count(),
            'recent' => $uncategorized()
                ->orderByDesc('transaction_date')
                ->orderByDesc('created_at')
                ->limit(3)
                ->get(['id', 'description', 'amount', 'currency_code'])
                ->map(fn (Transaction $transaction): array => [
                    'id' => $transaction->id,
                    'description' => (string) $transaction->description,
                    'amount' => $transaction->amount,
                    'currency_code' => $transaction->currency_code,
                ])
                ->all(),
        ]);
    }
}
