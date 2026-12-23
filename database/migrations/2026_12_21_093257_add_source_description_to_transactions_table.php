<?php

use Illuminate\Database\Migrations\Migration;
use Illuminate\Database\Schema\Blueprint;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Facades\Schema;

return new class extends Migration
{
    /**
     * Keep the description exactly as it arrived, so a user can rename a
     * transaction while import dedup, rules and recurring detection keep
     * matching on the bank's (or the file's) own text.
     *
     * Existing rows have never been renamed, so their description is their
     * source description. The backfill walks the table by id in batches so it
     * never locks the whole of it at once; consumers fall back to
     * `description` while it is still running. Rerunning it only resumes the
     * backfill.
     */
    public function up(): void
    {
        if (! Schema::hasColumn('transactions', 'source_description')) {
            Schema::table('transactions', function (Blueprint $table) {
                $table->text('source_description')->nullable()->after('description');
            });
        }

        DB::table('transactions')
            ->select('id')
            ->whereNull('source_description')
            ->chunkById(1000, function ($transactions): void {
                DB::table('transactions')
                    ->whereIn('id', $transactions->pluck('id'))
                    ->whereNull('source_description')
                    ->update(['source_description' => DB::raw('description')]);
            });
    }

    public function down(): void
    {
        Schema::table('transactions', function (Blueprint $table) {
            $table->dropColumn('source_description');
        });
    }
};
