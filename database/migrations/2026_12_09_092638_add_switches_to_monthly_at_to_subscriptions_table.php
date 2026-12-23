<?php

use Illuminate\Database\Migrations\Migration;
use Illuminate\Database\Schema\Blueprint;
use Illuminate\Support\Facades\Schema;

/**
 * The renewal on which a yearly subscription moves to the monthly price, set
 * when the user takes the cancel flow's "switch to monthly" offer
 * (`App\Actions\Subscription\ScheduleSwitchToMonthly`). Stripe carries the
 * change as a subscription schedule; this date is what the app reads to show
 * it and to release that schedule before anything else changes the plan.
 */
return new class extends Migration
{
    public function up(): void
    {
        Schema::table('subscriptions', function (Blueprint $table) {
            $table->timestamp('switches_to_monthly_at')->nullable()->after('pause_resumes_at');
        });
    }

    public function down(): void
    {
        Schema::table('subscriptions', function (Blueprint $table) {
            $table->dropColumn('switches_to_monthly_at');
        });
    }
};
