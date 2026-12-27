<?php

it('shows the privacy policy to a guest', function () {
    visit('/privacy')
        ->assertTitleContains('Privacy Policy')
        ->assertSee('Privacy Policy')
        ->assertNoJavascriptErrors();
});

it('shows the terms of service to a guest', function () {
    visit('/terms')
        ->assertTitleContains('Terms of Service')
        ->assertSee('Terms of Service')
        ->assertNoJavascriptErrors();
});
