<?php

namespace App\Models;

use App\Enums\RecurringChargeKind;
use App\Enums\RecurringChargeKindSource;
use App\Models\Concerns\BelongsToSpace;
use Illuminate\Database\Eloquent\Concerns\HasUuids;
use Illuminate\Database\Eloquent\Model;
use Illuminate\Database\Eloquent\Relations\BelongsTo;

/**
 * The kind a recurring charge was given, named by its charge key (see
 * RecurringCharge::$key), and by whom: the user, or the AI. The AI leaves
 * `kind` empty when it could not tell; the user's choice always wins.
 *
 * @property string $id
 * @property string $user_id
 * @property string $charge_key
 * @property ?RecurringChargeKind $kind
 * @property RecurringChargeKindSource $source
 */
class ForecastRecurringKind extends Model
{
    use BelongsToSpace, HasUuids;

    protected $fillable = [
        'user_id',
        'space_id',
        'charge_key',
        'kind',
        'source',
    ];

    /** @var list<string> */
    protected $hidden = [
        'space_id',
    ];

    protected function casts(): array
    {
        return [
            'kind' => RecurringChargeKind::class,
            'source' => RecurringChargeKindSource::class,
        ];
    }

    /** @return BelongsTo<User, $this> */
    public function user(): BelongsTo
    {
        return $this->belongsTo(User::class);
    }
}
