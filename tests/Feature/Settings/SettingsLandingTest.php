<?php

use App\Models\User;

test('settings opens on the preferences, not on manage accounts', function () {
    $user = User::factory()->onboarded()->create();

    $this->actingAs($user)
        ->get('/settings')
        ->assertRedirect('/settings/appearance');
});

test('the categorization pages keep their settings urls', function (string $url, string $component) {
    $user = User::factory()->onboarded()->create();

    $this->actingAs($user)
        ->get($url)
        ->assertOk()
        ->assertInertia(fn ($page) => $page->component($component));
})->with([
    'categories' => ['/settings/categories', 'settings/categories'],
    'labels' => ['/settings/labels', 'settings/labels'],
    'rules' => ['/settings/automation-rules', 'settings/automation-rules'],
    'manage accounts' => ['/settings/accounts', 'settings/accounts'],
]);
