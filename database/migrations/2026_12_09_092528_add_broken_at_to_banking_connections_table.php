<?php

use Carbon\CarbonImmutable;
use Illuminate\Database\Migrations\Migration;
use Illuminate\Database\Schema\Blueprint;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Facades\Schema;

return new class extends Migration
{
    /**
     * Run the migrations.
     */
    public function up(): void
    {
        Schema::table('banking_connections', function (Blueprint $table) {
            $table->timestamp('broken_at')->nullable()->after('consecutive_sync_failures');
        });

        $this->backfillBrokenAt();
    }

    /**
     * Reverse the migrations.
     */
    public function down(): void
    {
        Schema::table('banking_connections', function (Blueprint $table) {
            $table->dropColumn('broken_at');
        });
    }

    /**
     * Connections already expired or errored get the best guess we have at when
     * they stopped working: the earliest of the consent's end (when it has
     * passed), the last good sync of an errored one, and the row's last write.
     * An expired consent's `valid_until` is the exact moment; for an error the
     * last successful sync is the closest we can get, since every retry since
     * has moved `updated_at`.
     */
    private function backfillBrokenAt(): void
    {
        DB::table('banking_connections')
            ->whereIn('status', ['expired', 'error'])
            ->whereNull('broken_at')
            ->orderBy('id')
            ->select(['id', 'status', 'valid_until', 'last_synced_at', 'updated_at'])
            ->chunk(500, function ($connections): void {
                foreach ($connections as $connection) {
                    $candidates = array_filter([
                        $connection->updated_at,
                        $connection->valid_until !== null && CarbonImmutable::parse($connection->valid_until)->isPast()
                            ? $connection->valid_until
                            : null,
                        $connection->status === 'error' ? $connection->last_synced_at : null,
                    ]);

                    if ($candidates === []) {
                        continue;
                    }

                    DB::table('banking_connections')
                        ->where('id', $connection->id)
                        ->update(['broken_at' => min(array_map(
                            fn (string $timestamp): CarbonImmutable => CarbonImmutable::parse($timestamp),
                            $candidates,
                        ))]);
                }
            });
    }
};
