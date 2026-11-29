<?php

use Illuminate\Database\Migrations\Migration;
use Illuminate\Database\Schema\Blueprint;
use Illuminate\Support\Facades\Schema;

return new class extends Migration
{
    /**
     * Whether the user says a recurring charge is a subscription or a fixed
     * cost, overriding the kind worked out for it (see
     * RecurringChargesPresenter), named by its charge key.
     */
    public function up(): void
    {
        Schema::create('forecast_recurring_kinds', function (Blueprint $table) {
            $table->uuid('id')->primary();
            $table->foreignUuid('user_id')->constrained()->cascadeOnDelete();
            $table->uuid('space_id')->nullable()->index();
            $table->string('charge_key', 64);
            $table->string('kind', 16);
            $table->timestamps();

            $table->unique(['user_id', 'space_id', 'charge_key']);
        });
    }

    public function down(): void
    {
        Schema::dropIfExists('forecast_recurring_kinds');
    }
};
