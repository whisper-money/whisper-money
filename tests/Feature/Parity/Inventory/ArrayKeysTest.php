<?php

use App\Services\Parity\Inventory\Support\ArrayKeys;
use Tests\Fixtures\Parity\Inventory\ShapeFixture;

test('reads the keys a method builds its array with, skipping nested option arrays', function () {
    expect(app(ArrayKeys::class)->of(new ReflectionMethod(ShapeFixture::class, 'rules')))
        ->toBe(['amount', 'extra', 'name', 'options']);
});
