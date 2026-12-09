<?php

use App\Models\Account;
use App\Models\RealEstateDetail;
use App\Models\User;
use App\Policies\RealEstateDetailPolicy;
use Illuminate\Support\Facades\Gate;

/*
 * RealEstateDetailPolicy: only the owner of the account a property belongs to
 * may view, update or delete its details. No route authorizes against it today
 * (the real-estate endpoints authorize the account), so it is checked through
 * the gate directly.
 */

test('the policy is the one registered for real estate details', function () {
    expect(Gate::getPolicyFor(RealEstateDetail::class))->toBeInstanceOf(RealEstateDetailPolicy::class);
});

test('the account owner may view, update and delete the property details', function (string $ability) {
    $owner = User::factory()->create();
    $detail = RealEstateDetail::factory()->create([
        'account_id' => Account::factory()->realEstate()->create(['user_id' => $owner->id])->id,
    ]);

    expect($owner->can($ability, $detail))->toBeTrue();
})->with(['view', 'update', 'delete']);

test('another user may not view, update or delete the property details', function (string $ability) {
    $detail = RealEstateDetail::factory()->create([
        'account_id' => Account::factory()->realEstate()->create(['user_id' => User::factory()->create()->id])->id,
    ]);

    expect(User::factory()->create()->can($ability, $detail))->toBeFalse();
})->with(['view', 'update', 'delete']);
