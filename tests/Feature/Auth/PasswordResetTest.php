<?php

use App\Models\User;
use Illuminate\Auth\Notifications\ResetPassword;
use Illuminate\Support\Facades\Hash;
use Illuminate\Support\Facades\Notification;

test('password can be reset with valid token', function () {
    Notification::fake();

    $user = User::factory()->create();

    $this->post(route('password.email'), ['email' => $user->email]);

    Notification::assertSentTo($user, ResetPassword::class, function ($notification) use ($user) {
        $response = $this->post(route('password.update'), [
            'token' => $notification->token,
            'email' => $user->email,
            'password' => 'password',
            'password_confirmation' => 'password',
        ]);

        $response
            ->assertSessionHasNoErrors()
            ->assertRedirect(route('login'));

        return true;
    });
});

test('reset password screen renders the email from the link', function () {
    $this->get(route('password.reset', ['token' => 'token', 'email' => 'jane@example.com']))
        ->assertOk()
        ->assertInertia(fn ($page) => $page
            ->component('auth/reset-password')
            ->where('token', 'token')
            ->where('email', 'jane@example.com'));
});

test('reset password screen renders without an email in the link', function () {
    $this->get(route('password.reset', ['token' => 'token']))
        ->assertOk()
        ->assertInertia(fn ($page) => $page
            ->component('auth/reset-password')
            ->where('token', 'token')
            ->where('email', null));
});

test('password can be reset with the email typed in the form when the link has none', function () {
    Notification::fake();

    $user = User::factory()->create();

    $this->post(route('password.email'), ['email' => $user->email]);

    Notification::assertSentTo($user, ResetPassword::class, function ($notification) use ($user) {
        $this->get(route('password.reset', ['token' => $notification->token]))
            ->assertInertia(fn ($page) => $page->where('email', null));

        $this->post(route('password.update'), [
            'token' => $notification->token,
            'email' => $user->email,
            'password' => 'new-password',
            'password_confirmation' => 'new-password',
        ])
            ->assertSessionHasNoErrors()
            ->assertRedirect(route('login'));

        expect(Hash::check('new-password', $user->fresh()->password))->toBeTrue();

        return true;
    });
});

test('the forgot password screen renders', function () {
    $this->get(route('password.request'))
        ->assertOk()
        ->assertInertia(fn ($page) => $page
            ->component('auth/forgot-password')
            ->where('status', null));
});

test('the forgot password screen shows the status after a link was sent', function () {
    Notification::fake();

    $user = User::factory()->create();

    $this->from(route('password.request'))
        ->post(route('password.email'), ['email' => $user->email])
        ->assertRedirect(route('password.request'));

    $this->get(route('password.request'))
        ->assertOk()
        ->assertInertia(fn ($page) => $page
            ->component('auth/forgot-password')
            ->where('status', 'We have emailed your password reset link.'));
});

test('the forgot password screen is only for guests', function () {
    $this->actingAs(User::factory()->create())
        ->get(route('password.request'))
        ->assertRedirect(route('dashboard', absolute: false));
});
