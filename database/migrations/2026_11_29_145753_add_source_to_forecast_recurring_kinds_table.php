<?php

use Illuminate\Database\Migrations\Migration;
use Illuminate\Database\Schema\Blueprint;
use Illuminate\Support\Facades\Schema;

return new class extends Migration
{
    /**
     * Who gave a recurring charge its kind: the user, by moving it, or the AI
     * (Pro users with AI consent). A kind left empty is one the AI looked at
     * and could not tell, so it is not asked again.
     */
    public function up(): void
    {
        Schema::table('forecast_recurring_kinds', function (Blueprint $table) {
            $table->string('kind', 16)->nullable()->change();
            $table->string('source', 8)->default('user')->after('kind');
        });
    }

    public function down(): void
    {
        Schema::table('forecast_recurring_kinds', function (Blueprint $table) {
            $table->dropColumn('source');
        });
    }
};
