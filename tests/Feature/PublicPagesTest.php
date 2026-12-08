<?php

use Inertia\Testing\AssertableInertia as Assert;

it('answers the health check', function () {
    $this->get('/up')->assertOk();
});

it('shows the privacy policy to a guest', function () {
    $this->get(route('privacy'))
        ->assertOk()
        ->assertInertia(fn (Assert $page) => $page->component('privacy'));
});

it('shows the terms of service to a guest', function () {
    $this->get(route('terms'))
        ->assertOk()
        ->assertInertia(fn (Assert $page) => $page->component('terms'));
});
