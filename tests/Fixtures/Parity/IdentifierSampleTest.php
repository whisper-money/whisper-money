<?php

/*
 * Not part of any suite: ParityTestIdentifierTest runs this file through
 * `pest --log-junit` and checks that the IDs read from the JUnit report are the
 * IDs TestIdentifier derives from this source. Every shape of test name Pest can
 * produce belongs here.
 */

it('names a plain it test', function () {
    expect(true)->toBeTrue();
});

test('names a plain test without the it prefix', function () {
    expect(true)->toBeTrue();
});

it('keeps quotes "double" and \'single\', colons :: and arrows → in a name', function () {
    expect(true)->toBeTrue();
});

it('keeps a comment terminator */ in a name', function () {
    expect(true)->toBeTrue();
});

it('joins '.'concatenated literals', function () {
    expect(true)->toBeTrue();
});

it('collapses a named dataset into one test', function (int $value) {
    expect($value)->toBeInt();
})->with(['one' => [1], 'two with data set inside' => [2]]);

it('collapses an unnamed dataset into one test', function (int $value) {
    expect($value)->toBeInt();
})->with([1, 2, 3]);

describe('an outer block', function () {
    it('prefixes the describe', function () {
        expect(true)->toBeTrue();
    });

    describe('an inner `block`', function () {
        test('prefixes every describe level', function () {
            expect(true)->toBeTrue();
        });

        it('combines describes and datasets', function (string $value) {
            expect($value)->toBeString();
        })->with(['a', 'b']);
    });
});

todo('lists a todo as a test');
