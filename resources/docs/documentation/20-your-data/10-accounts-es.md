# Cuentas

Las cuentas son la base de Whisper Money. Guardan saldos, transacciones e historial.

{{TOC}}

## Inicio rápido

1. Crea una cuenta por cada lugar donde tienes o debes dinero.
2. Elige el tipo que mejor encaje con la cuenta real.
3. Añade saldos para cuentas que solo necesitan seguimiento de valor. A una
   tarjeta de crédito ponle su límite de crédito en su lugar.
4. Importa transacciones para cuentas con actividad diaria.
5. Revisa la página de Cuentas para ver saldos y evolución del patrimonio neto.

¿Te mudas desde otra app? [Importar desde otra app](/documentation/import-from-another-app)
crea tus cuentas a partir de su exportación, con su banco, su tipo, su moneda y
sus saldos diarios.

## Mapa de cuentas

```mermaid
flowchart TD
    %% diagram: account-map-es
    account[Cuenta] --> balances[Historial de saldos]
    account --> transactions[Transacciones]
    balances --> networth[Patrimonio neto]
    transactions --> cashflow[Flujo de caja]
```

## Tipos de cuenta

<div class="cards-wrapper">

<div class="card">
### Corriente

Usa este tipo para cuentas bancarias del día a día.

Útil para:

- Ingresos de salario
- Pagos con tarjeta
- Facturas
- Gasto diario

</div>

<div class="card">
### Ahorro

Usa este tipo para dinero que mantienes apartado.

Útil para:

- Fondo de emergencia
- Objetivos a corto plazo
- Dinero que no gastas a diario

</div>

<div class="card">
### Tarjeta de crédito

Usa este tipo para tarjetas de crédito.

Una tarjeta de crédito no tiene saldo. Tiene un límite de crédito, lo que has
dispuesto de él y una estimación del próximo extracto que se cargará. Las
tarjetas de crédito quedan fuera del patrimonio neto por completo.

[Tarjetas de crédito](/documentation/accounts/credit-cards) explica cómo funciona
todo.

</div>

<div class="card">
### Inversión

Usa este tipo para cuentas de broker o inversión.

Normalmente son cuentas de solo saldo. Sigues su valor en el tiempo en vez de transacciones diarias.

Apunta lo que has puesto y la cuenta te muestra cuánto ha ganado. Las cuentas
de ahorro y de jubilación pueden hacer lo mismo.

</div>

<div class="card">
### Jubilación

Usa este tipo para pensiones o cuentas de jubilación.

Como las inversiones, suelen centrarse en historial de saldo y crecimiento a largo plazo.

</div>

<div class="card">
### Préstamo

Usa este tipo para dinero que debes.

Ejemplos:

- Hipoteca
- Préstamo personal
- Préstamo estudiantil

Añade los detalles del préstamo para seguir su amortización: la tasa de interés
anual (del 0 % al 100 %), el plazo en meses y el importe original van juntos, y
la fecha de inicio es opcional.

Cuando los préstamos se incluyen en el patrimonio neto, son el único tipo de
cuenta que lo reduce: el importe debido se resta de tus activos.

</div>

<div class="card">
### Inmueble

Usa este tipo para el valor de una propiedad.

Puedes seguir el valor de mercado y enlazar un préstamo cuando la propiedad tiene hipoteca.

</div>

<div class="card">
### Otros

Usa este tipo cuando ningún otro encaje.

Mantén un nombre claro para recordar qué representa la cuenta.

</div>
</div>

## Cuentas transaccionales y cuentas de solo saldo

Algunas cuentas se siguen mejor con transacciones. Otras se siguen mejor con saldos.

Usa transacciones para:

- Cuentas corrientes
- Tarjetas de crédito
- Cuentas de ahorro con movimientos frecuentes

Usa saldos para:

- Cuentas de inversión
- Cuentas de jubilación
- Inmuebles
- Préstamos

## Saldos, valores de mercado e importes debidos

Whisper Money usa palabras distintas según el tipo de cuenta.

- Las cuentas normales usan **saldo**.
- Las cuentas de préstamo usan **importe debido**.
- Las cuentas de inmueble usan **valor de mercado**.
- Las tarjetas de crédito no tienen saldo: usan **límite de crédito** y
  **dispuesto**.

Así el lenguaje se acerca más a lo que significa el número.

## Cantidad invertida y ganancia

Las cuentas de inversión, jubilación y ahorro pueden guardar una **cantidad
invertida** junto al saldo: lo que has puesto, no lo que vale ahora. Escríbela al
crear la cuenta, o con cada saldo cuando lo actualices. Si solo sabes lo que has
puesto, la cuenta empieza con un saldo igual a esa cantidad.

En cuanto hay una cantidad invertida guardada, la página de la cuenta muestra
tres tarjetas:

- **Valor actual**, el último saldo.
- **Invertido**, lo que has puesto.
- **Ganancia**, la diferencia, y lo que supone en porcentaje de lo invertido. Si
  la cuenta vale menos de lo que pusiste, se lee como una pérdida.

La cantidad invertida está siempre en la moneda de la cuenta, igual que su saldo.

## Patrimonio neto

El patrimonio neto suma los saldos de tus cuentas. No todos los tipos cuentan
igual:

- Las cuentas corrientes, de ahorro, inversión, jubilación y otros suman.
- Las tarjetas de crédito nunca cuentan: lo que debes en ellas ni se suma ni se
  resta.
- Los préstamos restan lo que debes y los inmuebles suman su valor de mercado,
  pero solo si los incluyes.

Usa el botón de ajustes del gráfico de patrimonio neto para activar o desactivar
**Incluir préstamos** e **Incluir bienes raíces**. La elección vale para tu
patrimonio neto en todas partes, no solo en el gráfico: los totales del panel,
tus logros y el correo del resumen mensual también la siguen. Los dos empiezan
desactivados para los usuarios nuevos, así que tu primer gráfico muestra el
dinero que puedes usar y no una hipoteca o un piso. Quien ya usaba Whisper Money
mantiene el ajuste que tenía.

## Cuentas conectadas y manuales

Puedes llevar una cuenta al día a mano o conectarla para que se actualice sola.

- **Las cuentas manuales** encajan con un banco que no está disponible, o con una
  cuenta que solo actualizas de vez en cuando. Añades las transacciones tú o las
  importas desde un archivo.
- **Las cuentas conectadas** se sincronizan solas. Un banco trae transacciones y
  saldos; un bróker o un exchange de criptomonedas, conectado con una clave API
  de solo lectura, trae saldos.

Conectar forma parte del plan de pago. Las cuentas manuales, las importaciones y
todo lo que se construye sobre ellas funcionan sin él.

[Conexiones bancarias](/documentation/accounts/bank-connections) explica cómo
conectar, qué trae cada sincronización y qué hacer cuando caduca una conexión. La
[página de integraciones](/integraciones) lista todos los bancos y aplicaciones
que se pueden conectar hoy.

## Archivar una cuenta

Archiva una cuenta que ya no uses en lugar de borrarla.

Una cuenta archivada:

- Sale de la lista de cuentas y de los selectores para datos nuevos.
- Conserva sus transacciones y su historial de saldos, así que los meses
  anteriores mantienen las cifras que ya tenían.
- Se puede recuperar en cualquier momento: abre **Cuentas archivadas** al final
  de la página **Cuentas** y pulsa **Desarchivar**.

Archivar no es lo mismo que ocultar una cuenta del panel. Ocultarla solo la quita
de esa vista; la cuenta sigue siendo seleccionable en todo lo demás.

## Cuentas compartidas

Una cuenta puede registrar qué parte de ella es tuya. Úsalo para cuentas que de
verdad compartes, como una cuenta doméstica común o un inmueble en copropiedad.

Abre **Editar cuenta** y rellena **Mi parte de esta cuenta (%)**. La parte va de
1 a 100, y 100 significa que la cuenta es entera tuya. Si dejas el campo vacío,
se mantiene la parte que la cuenta ya tenía.

A partir de ahí, los ingresos y gastos solo cuentan en tus propias cifras en ese
porcentaje. En una cuenta al 50/50, una compra del súper compartida cuenta como
la mitad de lo que cobró el banco en:

- Flujo de caja
- Presupuestos
- Gasto por etiqueta

La cuenta en sí no cambia. Sigue mostrando el saldo real y el importe real de
cada transacción, porque eso es lo que se movió de verdad. Dentro de un
presupuesto, las transacciones que vienen de una cuenta con una parte inferior
al 100 % aparecen marcadas, así ves cuáles cuentan solo en parte.

El saldo se deja entero por defecto, así que cuenta completo en el patrimonio
neto. Cuando la parte es inferior al 100 %, aparece una casilla debajo del campo:
**Aplicarlo también al saldo, para que solo mi parte cuente en el patrimonio
neto**. Márcala para algo como un piso del que tienes la mitad, donde solo la
mitad del valor es realmente tuya.

Cambiar la parte más adelante también reescribe lo que la cuenta ya ha gastado
en tus presupuestos, incluidos los periodos pasados. Los presupuestos guardan lo
que aportó cada transacción en el momento en que se asignó, así que se
recalculan con la parte nueva. El flujo de caja y el patrimonio neto se
calculan al leerlos, así que recogen la parte nueva por su cuenta.

Cuando una transacción concreta no sigue el reparto de la cuenta, como una
compra de la cuenta común que era solo tuya, ponle su propia parte con
[Mi parte](/documentation/transactions/my-share). Las transacciones con parte
propia la conservan aunque cambies la de la cuenta.

## Preguntas frecuentes

### ¿Por qué mi préstamo reduce el patrimonio neto?

Un préstamo es dinero que debes. Cuando los préstamos están incluidos, Whisper
Money lo resta de tus activos al calcular el patrimonio neto. Desactiva **Incluir
préstamos** en los ajustes del gráfico de patrimonio neto para dejarlo fuera.

### ¿Por qué mi préstamo o mi piso no aparecen en el patrimonio neto?

Los préstamos y los inmuebles empiezan desactivados para los usuarios nuevos.
Activa **Incluir préstamos** o **Incluir bienes raíces** en los ajustes del
gráfico de patrimonio neto.

### ¿Por qué mi tarjeta de crédito no reduce el patrimonio neto?

Una tarjeta de crédito es una cuenta de gasto, no patrimonio. Whisper Money sigue
cuánto has dispuesto de su límite en la propia tarjeta y lo deja fuera del total
de patrimonio neto, así que pagar la tarjeta no mueve esa cifra.

### ¿Por qué los inmuebles usan valor de mercado?

El número importante de una propiedad es su valor estimado actual. Ese valor puede cambiar con el tiempo.

### ¿Debería crear una cuenta o combinar varias?

Crea cuentas separadas cuando el dinero esté separado en la vida real. Los informes serán más claros.

### ¿Por qué han cambiado mis presupuestos pasados al editar la parte de una cuenta?

Los presupuestos registran lo que aportó cada transacción en el momento en que se
asignó, así que cambiar la parte reescribe esa aportación en todos los periodos,
incluidos los cerrados. Así una cuenta al 50/50 se ve igual en enero que hoy.
