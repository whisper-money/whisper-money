<?php

use Illuminate\Database\Migrations\Migration;
use Illuminate\Database\Schema\Blueprint;
use Illuminate\Support\Facades\Schema;

return new class extends Migration
{
    /**
     * The automation rule that tags what lands in the goal's savings account.
     * Kept on the goal so switching how a goal counts can retire exactly that
     * rule, never one the user wrote that happens to tag the same label.
     */
    public function up(): void
    {
        Schema::table('savings_goals', function (Blueprint $table) {
            $table->foreignUuid('auto_tag_rule_id')->nullable()->after('auto_tag_account_id')->constrained('automation_rules')->nullOnDelete();
        });
    }

    public function down(): void
    {
        Schema::table('savings_goals', function (Blueprint $table) {
            $table->dropConstrainedForeignId('auto_tag_rule_id');
        });
    }
};
