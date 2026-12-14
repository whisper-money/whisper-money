<?php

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
            $table->string('action_required_reason')->nullable()->after('broken_at');
        });

        $this->backfillActionRequiredReason();
    }

    /**
     * Reverse the migrations.
     */
    public function down(): void
    {
        Schema::table('banking_connections', function (Blueprint $table) {
            $table->dropColumn('action_required_reason');
        });
    }

    /**
     * Connections that already wait on their owner get the reason the sync job
     * would have recorded, so they stay in the banner and the reconnect
     * reminders. An expired consent is the one reason with a status of its own.
     * An errored connection out of its scheduled retry budget is an auth
     * failure when it sits above the budget (the job parks those at budget + 1)
     * and a sync that kept failing otherwise. The literals mirror
     * `SyncBankingConnectionJob::MAX_SCHEDULED_RETRIES` (3) at the time of
     * writing, on purpose: a migration must not move when the constant does.
     */
    private function backfillActionRequiredReason(): void
    {
        DB::table('banking_connections')
            ->whereNull('action_required_reason')
            ->where('status', 'expired')
            ->update(['action_required_reason' => 'consent_expired']);

        DB::table('banking_connections')
            ->whereNull('action_required_reason')
            ->where('status', 'error')
            ->where('consecutive_sync_failures', '>', 3)
            ->update(['action_required_reason' => 'auth_failed']);

        DB::table('banking_connections')
            ->whereNull('action_required_reason')
            ->where('status', 'error')
            ->where('consecutive_sync_failures', 3)
            ->update(['action_required_reason' => 'sync_failing']);
    }
};
