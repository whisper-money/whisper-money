<?php

namespace App\Models;

use App\Models\Concerns\BelongsToSpace;
use Database\Factories\ForecastRecurringViewFactory;
use Illuminate\Database\Eloquent\Concerns\HasUuids;
use Illuminate\Database\Eloquent\Factories\HasFactory;
use Illuminate\Database\Eloquent\Model;
use Illuminate\Database\Eloquent\Relations\BelongsTo;
use Illuminate\Support\Carbon;

/**
 * A recurring charge the user has seen, named by its charge key (see
 * RecurringCharge::$key): opening the Transactions page's "Recurring
 * charges" panel marks every charge in it as seen. A charge with no row is
 * new, and the panel's header button counts it.
 *
 * @property string $id
 * @property string $user_id
 * @property string $charge_key
 * @property Carbon $seen_at
 */
class ForecastRecurringView extends Model
{
    /** @use HasFactory<ForecastRecurringViewFactory> */
    use BelongsToSpace, HasFactory, HasUuids;

    public $timestamps = false;

    protected $fillable = [
        'user_id',
        'space_id',
        'charge_key',
        'seen_at',
    ];

    /** @var list<string> */
    protected $hidden = [
        'space_id',
    ];

    protected function casts(): array
    {
        return [
            'seen_at' => 'datetime',
        ];
    }

    /** @return BelongsTo<User, $this> */
    public function user(): BelongsTo
    {
        return $this->belongsTo(User::class);
    }
}
