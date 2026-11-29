<?php

namespace App\Models;

use App\Enums\RecurringChargeKind;
use App\Models\Concerns\BelongsToSpace;
use Illuminate\Database\Eloquent\Concerns\HasUuids;
use Illuminate\Database\Eloquent\Model;
use Illuminate\Database\Eloquent\Relations\BelongsTo;

/**
 * The kind the user gave a recurring charge, named by its charge key (see
 * RecurringCharge::$key): it overrides the one worked out for it.
 *
 * @property string $id
 * @property string $user_id
 * @property string $charge_key
 * @property RecurringChargeKind $kind
 */
class ForecastRecurringKind extends Model
{
    use BelongsToSpace, HasUuids;

    protected $fillable = [
        'user_id',
        'space_id',
        'charge_key',
        'kind',
    ];

    /** @var list<string> */
    protected $hidden = [
        'space_id',
    ];

    protected function casts(): array
    {
        return [
            'kind' => RecurringChargeKind::class,
        ];
    }

    /** @return BelongsTo<User, $this> */
    public function user(): BelongsTo
    {
        return $this->belongsTo(User::class);
    }
}
