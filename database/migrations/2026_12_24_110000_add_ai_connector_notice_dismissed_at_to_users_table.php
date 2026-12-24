<?php

use Illuminate\Database\Migrations\Migration;
use Illuminate\Database\Schema\Blueprint;
use Illuminate\Support\Facades\Schema;

/**
 * When the user said no to the dashboard notice about the AI Connector.
 *
 * Kept on the user rather than in the browser, so saying no on the laptop
 * counts on the phone too. Null means it was never dismissed.
 */
return new class extends Migration
{
    public function up(): void
    {
        Schema::table('users', function (Blueprint $table) {
            $table->timestamp('ai_connector_notice_dismissed_at')->nullable()->after('dashboard_setup_dismissed_at');
        });
    }

    public function down(): void
    {
        Schema::table('users', function (Blueprint $table) {
            $table->dropColumn('ai_connector_notice_dismissed_at');
        });
    }
};
