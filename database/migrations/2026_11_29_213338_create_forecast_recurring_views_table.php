<?php

use Illuminate\Database\Migrations\Migration;
use Illuminate\Database\Schema\Blueprint;
use Illuminate\Support\Facades\Schema;

return new class extends Migration
{
    /**
     * The recurring charges a user has seen on the Transactions page's
     * panel, named by their charge key (see RecurringCharge::$key): a charge
     * with no row here is new to them, and its header button counts it.
     */
    public function up(): void
    {
        Schema::create('forecast_recurring_views', function (Blueprint $table) {
            $table->uuid('id')->primary();
            $table->foreignUuid('user_id')->constrained()->cascadeOnDelete();
            $table->foreignUuid('space_id')->constrained()->cascadeOnDelete();
            $table->string('charge_key', 64);
            $table->timestamp('seen_at');

            $table->unique(['user_id', 'space_id', 'charge_key']);
        });
    }

    public function down(): void
    {
        Schema::dropIfExists('forecast_recurring_views');
    }
};
