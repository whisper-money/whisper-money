<?php

use Illuminate\Database\Migrations\Migration;
use Illuminate\Database\Schema\Blueprint;
use Illuminate\Support\Facades\Schema;

return new class extends Migration
{
    /**
     * The state a user widget keeps, declared by its manifest: the latest
     * value of each key and when it was written. Null until the first write.
     */
    public function up(): void
    {
        Schema::table('widget_definitions', function (Blueprint $table) {
            $table->json('state')->nullable()->after('manifest');
        });
    }

    public function down(): void
    {
        Schema::table('widget_definitions', function (Blueprint $table) {
            $table->dropColumn('state');
        });
    }
};
