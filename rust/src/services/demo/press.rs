//! `App\Services\Demo\PressDataset`: the seed data behind the press account, a plausible Spanish
//! financial life, so a journalist asking "¿en qué me gasté el dinero en julio?" or "recategoriza
//! los gastos de Amazon como Hogar" gets an interesting answer on the first try. Amounts are in
//! cents. The person is invented; nothing here belongs to anyone.

use super::transactions::{Frequency, Template, template};
use super::{
    Dataset, SeedAccount, SeedBudget, SeedLabel, SeedLoan, SeedProperty, SeedRule, account, description_has,
    description_has_any, income_described_as, label, rule,
};
use crate::enums::{AccountType, BudgetPeriodType, PropertyType, RolloverType};

/// A nómina account, a shared one, savings, a card, two investment accounts, the flat and the
/// mortgage against it: enough for net worth to mean something and for the mortgage to show up as
/// a liability.
const ACCOUNTS: [SeedAccount; 8] = [
    account(
        "Cuenta Nómina",
        AccountType::Checking,
        Some("BBVA"),
        (280_000, 420_000),
        90_000,
    ),
    account(
        "Cuenta Compartida",
        AccountType::Checking,
        Some("BBVA"),
        (90_000, 180_000),
        45_000,
    ),
    account(
        "Ahorro Colchón",
        AccountType::Savings,
        Some("ING Direct"),
        (1_200_000, 1_650_000),
        40_000,
    ),
    account(
        "Tarjeta Visa BBVA",
        AccountType::CreditCard,
        Some("BBVA"),
        (30_000, 65_000),
        20_000,
    ),
    account(
        "Fondos Indexa",
        AccountType::Investment,
        Some("Indexa Capital"),
        (1_600_000, 2_100_000),
        120_000,
    ),
    account(
        "Cartera Binance",
        AccountType::Investment,
        Some("Binance"),
        (180_000, 320_000),
        60_000,
    ),
    SeedAccount {
        real_estate: Some(SeedProperty {
            property_type: PropertyType::Residential,
            address: "Calle de Antonio López, Madrid",
            purchase_price: 21_000_000,
            purchase_years_ago: 6,
            area_value: 78,
            area_unit: "sqm",
            revaluation_percentage: 2.5,
        }),
        ..account(
            "Piso en Carabanchel",
            AccountType::RealEstate,
            None,
            (24_500_000, 24_500_000),
            0,
        )
    },
    SeedAccount {
        loan: Some(SeedLoan {
            original_amount: 18_900_000,
            annual_interest_rate: 2.65,
            loan_term_months: 360,
            start_years_ago: 6,
        }),
        ..account(
            "Hipoteca Piso Carabanchel",
            AccountType::Loan,
            Some("BBVA"),
            (16_800_000, 16_800_000),
            0,
        )
    },
];

const LABELS: [SeedLabel; 4] = [
    label("Imprescindible", "green", 40),
    label("Recurrente", "blue", 25),
    label("Revisar", "amber", 15),
    label("Compartido con Javi", "purple", 12),
];

fn rules() -> Vec<SeedRule> {
    vec![
        rule("Nómina mensual", 5, income_described_as("nomina"), "Salary"),
        rule(
            "Compra semanal",
            10,
            description_has_any(&["mercadona", "carrefour", "lidl", "alcampo"]),
            "Groceries",
        ),
        rule(
            "Gasolineras",
            20,
            description_has_any(&["repsol", "cepsa", "galp"]),
            "Fuel",
        ),
        rule(
            "Suscripciones online",
            30,
            description_has_any(&["netflix", "spotify", "hbo", "filmin"]),
            "Online services",
        ),
        SeedRule {
            action_note: Some("Revisar si compensa el abono transporte"),
            ..rule(
                "Transporte urbano",
                40,
                description_has_any(&["cabify", "uber", "metro de madrid", "renfe"]),
                "Transportation expenses",
            )
        },
        rule(
            "Bizum a amigos",
            50,
            description_has("bizum"),
            "Other personal transfers",
        ),
    ]
}

/// Budgets whose current period is already under way, so the budget questions have progress to
/// report rather than an empty shell.
const BUDGETS: [SeedBudget; 3] = [
    SeedBudget {
        name: "Compra del mes",
        category_name: "Groceries",
        period_type: BudgetPeriodType::Monthly,
        period_start_day: 1,
        rollover_type: RolloverType::CarryOver,
        allocated_amount: 45_000,
    },
    SeedBudget {
        name: "Bares y restaurantes",
        category_name: "Cafes, restaurants, bars",
        period_type: BudgetPeriodType::Weekly,
        period_start_day: 1,
        rollover_type: RolloverType::Reset,
        allocated_amount: 6_000,
    },
    SeedBudget {
        name: "Ocio y cultura",
        category_name: "Theatre, music, cinema",
        period_type: BudgetPeriodType::Monthly,
        period_start_day: 1,
        rollover_type: RolloverType::Reset,
        allocated_amount: 12_000,
    },
];

/// Real Spanish merchants, at the frequency and size they actually hit a current account. One per
/// line, as in PHP.
#[rustfmt::skip]
const TEMPLATES: &[Template] = &[
    // Income.
    template("Nómina Indra Sistemas SA", 352000, 352000, "Salary", Frequency::Monthly).charged_to("Cuenta Nómina"),
    template("Paga extra Indra Sistemas SA", 300000, 320000, "Salary", Frequency::Biannual).charged_to("Cuenta Nómina"),
    template("Devolución IRPF Agencia Tributaria", 42000, 78000, "Tax return", Frequency::Yearly).charged_to("Cuenta Nómina"),
    template("Bizum de Javi (cena)", 1200, 3500, "Other personal transfers", Frequency::Monthly).charged_to("Cuenta Nómina"),
    template("Bizum de Laura (regalo Rocío)", 1500, 2500, "Other personal transfers", Frequency::Quarterly).charged_to("Cuenta Nómina"),
    template("Reembolso Amazon.es", 1900, 8900, "Returned payments", Frequency::Quarterly).charged_to("Tarjeta Visa BBVA"),
    template("Dividendo Iberdrola", 3200, 6800, "Other incoming payments", Frequency::Biannual).charged_to("Cuenta Nómina"),

    // Housing.
    template("Hipoteca BBVA", -78500, -78500, "Mortgage", Frequency::Monthly).charged_to("Cuenta Nómina"),
    template("Comunidad de propietarios", -6500, -6500, "Rent and maintenance", Frequency::Monthly).charged_to("Cuenta Nómina"),
    template("Iberdrola Clientes", -9800, -14500, "Electricity", Frequency::Monthly).charged_to("Cuenta Nómina"),
    template("Naturgy Iberia", -3200, -8900, "Natural gas", Frequency::Monthly).charged_to("Cuenta Nómina"),
    template("Canal de Isabel II", -2800, -4500, "Water", Frequency::Monthly).charged_to("Cuenta Nómina"),
    template("Movistar Fusión", -6999, -6999, "Telephone, internet, TV, computer", Frequency::Monthly).charged_to("Cuenta Nómina"),
    template("Vodafone España", -1599, -1599, "Telephone, internet, TV, computer", Frequency::Monthly).charged_to("Cuenta Nómina"),
    template("Seguro hogar Mapfre", -2450, -2450, "Insurance", Frequency::Monthly).charged_to("Cuenta Nómina"),
    template("Seguro coche Línea Directa", -3890, -3890, "Insurance", Frequency::Monthly).charged_to("Cuenta Nómina"),
    template("Adeslas seguro salud", -5600, -5600, "Insurance", Frequency::Monthly).charged_to("Cuenta Nómina"),
    template("IBI Ayuntamiento de Madrid", -32000, -32000, "Taxes and government fees", Frequency::Yearly).charged_to("Cuenta Nómina"),

    // Groceries.
    template("Mercadona", -7800, -4200, "Groceries", Frequency::Weekly).charged_to("Cuenta Compartida"),
    template("Mercadona Antonio López", -3000, -1400, "Groceries", Frequency::Frequent).charged_to("Cuenta Compartida"),
    template("Carrefour Market", -6800, -2900, "Groceries", Frequency::Biweekly).charged_to("Cuenta Compartida"),
    template("Lidl", -4500, -2200, "Groceries", Frequency::Biweekly).charged_to("Cuenta Compartida"),
    template("Alcampo", -11500, -6500, "Groceries", Frequency::Quarterly).charged_to("Cuenta Compartida"),
    template("Frutería La Huerta", -1800, -900, "Groceries", Frequency::Weekly).charged_to("Cuenta Compartida"),
    template("Panadería Viena La Baguette", -650, -280, "Groceries", Frequency::Frequent).charged_to("Cuenta Compartida"),
    template("Carnicería Hermanos Gómez", -2400, -1200, "Groceries", Frequency::Biweekly).charged_to("Cuenta Compartida"),

    // Eating out.
    template("Bar Manolo", -1400, -450, "Cafes, restaurants, bars", Frequency::Frequent).charged_to("Cuenta Compartida"),
    template("Cafetería La Rosa", -520, -180, "Cafes, restaurants, bars", Frequency::Frequent).charged_to("Cuenta Compartida"),
    template("Cervecería 100 Montaditos", -2200, -900, "Cafes, restaurants, bars", Frequency::Biweekly).charged_to("Cuenta Compartida"),
    template("Restaurante Casa Paco", -6800, -3200, "Cafes, restaurants, bars", Frequency::Monthly).charged_to("Cuenta Compartida"),
    template("Telepizza", -2100, -1400, "Cafes, restaurants, bars", Frequency::Biweekly).charged_to("Cuenta Compartida"),
    template("Taberna El Sur", -4500, -2200, "Cafes, restaurants, bars", Frequency::Monthly).charged_to("Cuenta Compartida"),
    template("Glovo", -2800, -1500, "Food delivery", Frequency::Biweekly).charged_to("Cuenta Compartida"),
    template("Just Eat", -2500, -1300, "Food delivery", Frequency::Biweekly).charged_to("Cuenta Compartida"),
    template("Uber Eats", -2600, -1400, "Food delivery", Frequency::Biweekly).charged_to("Cuenta Compartida"),

    // Transport.
    template("Repsol", -6800, -4200, "Fuel", Frequency::Biweekly).charged_to("Cuenta Nómina"),
    template("Cepsa", -6200, -3800, "Fuel", Frequency::Biweekly).charged_to("Cuenta Nómina"),
    template("Galp Energía", -5900, -3600, "Fuel", Frequency::Monthly).charged_to("Cuenta Nómina"),
    template("Abono transporte Metro de Madrid", -5460, -5460, "Transportation expenses", Frequency::Monthly).charged_to("Cuenta Nómina"),
    template("Renfe Cercanías", -1800, -560, "Transportation expenses", Frequency::Biweekly).charged_to("Cuenta Nómina"),
    template("Cabify", -1900, -780, "Transportation expenses", Frequency::Biweekly).charged_to("Cuenta Nómina"),
    template("Uber", -1700, -700, "Transportation expenses", Frequency::Biweekly).charged_to("Cuenta Nómina"),
    template("Parking Plaza Mayor", -1200, -400, "Parking", Frequency::Biweekly).charged_to("Cuenta Nómina"),
    template("Autopista AP-6 peaje", -980, -560, "Transportation expenses", Frequency::Monthly).charged_to("Cuenta Nómina"),
    template("Taller Midas revisión", -18500, -7500, "Vehicle purchase, maintenance", Frequency::Quarterly).charged_to("Cuenta Nómina"),
    template("ITV Madrid", -4200, -4200, "Vehicle purchase, maintenance", Frequency::Yearly).charged_to("Cuenta Nómina"),

    // Subscriptions.
    template("Netflix", -1399, -1399, "Online services", Frequency::Monthly).charged_to("Tarjeta Visa BBVA"),
    template("Spotify Premium Duo", -1499, -1499, "Online services", Frequency::Monthly).charged_to("Tarjeta Visa BBVA"),
    template("HBO Max", -999, -999, "Online services", Frequency::Monthly).charged_to("Tarjeta Visa BBVA"),
    template("Filmin", -799, -799, "Online services", Frequency::Monthly).charged_to("Tarjeta Visa BBVA"),
    template("Amazon Prime", -4990, -4990, "Online services", Frequency::Yearly).charged_to("Tarjeta Visa BBVA"),
    template("iCloud+ 200 GB", -299, -299, "Online services", Frequency::Monthly).charged_to("Tarjeta Visa BBVA"),
    template("El País suscripción digital", -999, -999, "Books, newspapers, magazines", Frequency::Monthly).charged_to("Tarjeta Visa BBVA"),

    // Shopping.
    template("Amazon.es", -5900, -1200, "Online transactions", Frequency::Weekly).charged_to("Tarjeta Visa BBVA"),
    template("El Corte Inglés", -12500, -3500, "Clothing and shoes", Frequency::Quarterly).charged_to("Tarjeta Visa BBVA"),
    template("Zara", -7900, -2990, "Clothing and shoes", Frequency::Monthly).charged_to("Tarjeta Visa BBVA"),
    template("Decathlon", -6500, -1900, "Sport and sports goods", Frequency::Monthly).charged_to("Tarjeta Visa BBVA"),
    template("IKEA Alcorcón", -15900, -3500, "Household goods", Frequency::Quarterly).charged_to("Tarjeta Visa BBVA"),
    template("Leroy Merlin", -9800, -2200, "Household goods", Frequency::Quarterly).charged_to("Tarjeta Visa BBVA"),
    template("Primor cosmética", -3200, -1200, "Beauty, cosmetics", Frequency::Monthly).charged_to("Tarjeta Visa BBVA"),
    template("Casa del Libro", -3500, -1500, "Books, newspapers, magazines", Frequency::Monthly).charged_to("Tarjeta Visa BBVA"),

    // Health, leisure, other.
    template("Farmacia Antonio López", -2800, -650, "Health and pharmaceuticals", Frequency::Biweekly).charged_to("Cuenta Nómina"),
    template("Clínica dental Vitaldent", -12000, -6000, "Health and pharmaceuticals", Frequency::Quarterly).charged_to("Cuenta Nómina"),
    template("Basic-Fit Madrid", -2999, -2999, "Sport and sports goods", Frequency::Monthly).charged_to("Tarjeta Visa BBVA"),
    template("Cines Yelmo Ideal", -2400, -1600, "Theatre, music, cinema", Frequency::Monthly).charged_to("Tarjeta Visa BBVA"),
    template("Teatro Lara entradas", -4800, -2800, "Theatre, music, cinema", Frequency::Quarterly).charged_to("Tarjeta Visa BBVA"),
    template("Peluquería Marisa", -3500, -1800, "Beauty, cosmetics", Frequency::Monthly).charged_to("Tarjeta Visa BBVA"),
    template("Vueling Airlines", -18500, -6500, "Accommodation, travel expenses", Frequency::Quarterly).charged_to("Tarjeta Visa BBVA"),
    template("Booking.com Cádiz", -32000, -14000, "Accommodation, travel expenses", Frequency::Biannual).charged_to("Tarjeta Visa BBVA"),
    template("Bizum a Javi (cena)", -3500, -1500, "Other personal transfers", Frequency::Monthly).charged_to("Cuenta Nómina"),
    template("Bizum a Laura (regalo)", -3000, -2000, "Other personal transfers", Frequency::Quarterly).charged_to("Cuenta Nómina"),
    template("Cuota Cruz Roja", -1000, -1000, "Other personal transfers", Frequency::Monthly).charged_to("Cuenta Nómina"),
    template("Retirada efectivo cajero BBVA", -12000, -6000, "Cash withdrawal", Frequency::Monthly).charged_to("Cuenta Nómina"),
    template("Aportación Indexa Capital", -30000, -30000, "Savings", Frequency::Monthly).charged_to("Cuenta Nómina"),
    template("Traspaso a Ahorro Colchón", -25000, -15000, "Own account", Frequency::Monthly).charged_to("Cuenta Nómina"),

    // The savings account's own side of the story: the transfer landing
    // in it and the interest it pays. Without these it holds a balance
    // no transaction ever explains.
    template("Traspaso desde Cuenta Nómina", 15000, 25000, "Own account", Frequency::Monthly).charged_to("Ahorro Colchón"),
    template("Intereses cuenta remunerada", 800, 2400, "Other incoming payments", Frequency::Quarterly).charged_to("Ahorro Colchón"),
    template("Multa DGT exceso velocidad", -10000, -10000, "Fines", Frequency::Yearly).charged_to("Cuenta Nómina"),
    template("Comisión mantenimiento BBVA", -1200, -1200, "Financial services and commission", Frequency::Quarterly).charged_to("Cuenta Nómina"),
];

pub(super) fn dataset() -> Dataset {
    Dataset {
        name: "Marta Ruiz Ferrer",
        locale: Some("es"),
        currency: "EUR",
        subscription_prefix: "sub_press_",
        accounts: ACCOUNTS.to_vec(),
        labels: LABELS.to_vec(),
        rules: rules(),
        budgets: BUDGETS.to_vec(),
        extra_categories: Vec::new(),
        transaction_templates: TEMPLATES.to_vec(),
    }
}
