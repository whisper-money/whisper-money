<?php

use App\Models\User;
use Illuminate\Support\Facades\DB;

test('the migration deletes the stored BrokerImports assignments, guest scope included, and nothing else', function () {
    $scope = User::class.'|'.User::factory()->create()->id;

    DB::table('features')->insert([
        ['name' => 'App\Features\BrokerImports', 'scope' => $scope, 'value' => 'true', 'created_at' => now(), 'updated_at' => now()],
        ['name' => 'App\Features\BrokerImports', 'scope' => '__laravel_null', 'value' => 'false', 'created_at' => now(), 'updated_at' => now()],
        ['name' => 'App\Features\OnboardingGateCopy', 'scope' => $scope, 'value' => 'true', 'created_at' => now(), 'updated_at' => now()],
    ]);

    $migration = require database_path('migrations/2026_11_29_183902_delete_broker_imports_feature_assignments.php');
    $migration->up();

    expect(DB::table('features')->pluck('name')->all())->toBe(['App\Features\OnboardingGateCopy']);
});
