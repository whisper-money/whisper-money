<?php

use App\Models\User;
use Inertia\Testing\AssertableInertia as Assert;

test('the confirm password screen renders', function () {
    $this->actingAs(User::factory()->create())
        ->get(route('password.confirm'))
        ->assertOk()
        ->assertInertia(fn (Assert $page) => $page->component('auth/confirm-password'));
});

test('the confirm password screen is only for signed-in users', function () {
    $this->get(route('password.confirm'))->assertRedirect(route('register'));
});

test('the right password confirms it and goes back to where the user was headed', function () {
    $user = User::factory()->create();

    $this->actingAs($user)->get(route('two-factor.show'))->assertRedirect(route('password.confirm'));

    $this->post(route('password.confirm.store'), ['password' => 'password'])
        ->assertSessionHasNoErrors()
        ->assertSessionHas('auth.password_confirmed_at')
        ->assertRedirect(route('two-factor.show'));

    $this->getJson(route('password.confirmation'))->assertOk()->assertExactJson(['confirmed' => true]);
});

test('the right password goes to the home path when nothing was intended', function () {
    $this->actingAs(User::factory()->create())
        ->post(route('password.confirm.store'), ['password' => 'password'])
        ->assertRedirect('/dashboard');
});

test('the right password answers JSON requests with an empty 201', function () {
    $this->actingAs(User::factory()->create())
        ->postJson(route('password.confirm.store'), ['password' => 'password'])
        ->assertCreated();
});

test('a wrong password is refused', function (array $payload) {
    $this->actingAs(User::factory()->create())
        ->from(route('password.confirm'))
        ->post(route('password.confirm.store'), $payload)
        ->assertRedirect(route('password.confirm'))
        ->assertSessionHasErrors(['password' => 'The provided password was incorrect.'])
        ->assertSessionMissing('auth.password_confirmed_at');

    $this->getJson(route('password.confirmation'))->assertOk()->assertExactJson(['confirmed' => false]);
})->with([
    'wrong password' => [['password' => 'not-the-password']],
    'no password' => [[]],
]);

test('a wrong password is a 422 for JSON requests', function () {
    $this->actingAs(User::factory()->create())
        ->postJson(route('password.confirm.store'), ['password' => 'not-the-password'])
        ->assertUnprocessable()
        ->assertJsonValidationErrors(['password' => 'The provided password was incorrect.']);
});

test('confirming the password needs a signed-in user', function () {
    $this->post(route('password.confirm.store'), ['password' => 'password'])->assertRedirect(route('register'));
    $this->postJson(route('password.confirm.store'), ['password' => 'password'])->assertUnauthorized();
});

test('the confirmed password status is false until the password is confirmed', function () {
    $this->actingAs(User::factory()->create())
        ->getJson(route('password.confirmation'))
        ->assertOk()
        ->assertExactJson(['confirmed' => false]);
});

test('the confirmed password status needs a signed-in user', function () {
    $this->getJson(route('password.confirmation'))->assertUnauthorized();
});
