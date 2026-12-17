# Valores e comportamento conhecidos

Esta reconstrução é um utilitário de controles Linux, não um jogo. Os valores do DS4Windows abaixo vêm da assembly gerenciada `DS4Windows.dll` versão 3.5.0.0; endereços/RVAs são de métodos IL, não de código nativo. O `.exe` é um apphost .NET: o Ghidra mostra que `FUN_14000f330` (0x14000f330) valida o nome da DLL vinculada, e `FUN_1400101a0` (0x1400101a0) encaminha para o host .NET 8.0.23. A inicialização CRT em `FUN_14001192c` (0x14001192c) não contém as regras de controle. Evidências: `ev_8e64e5f1e8c188f758b5c59cf065e82fac4aac3d904e016d2529599cb331d617`, `ev_db56784b303e5a9303256778b1025b07e20ad8b2b53e24c4e28185b113965d72`, `ev_dd6583ceb9d9c6003fcd744498062eedc40f4bca577925f838388d420c3519a2`.

## Defaults e regras do original recuperados do IL

| Grupo | Valor | Origem | Situação |
|---|---:|---|---|
| Deadzone radial geral | 0% | `StickDeadZoneInfo::Reset`, token `0x0600021e`, RVA `0x1cf40`, evidência `ev_d375e4dfa4327492f04e4c9dc6f9637f511281e8918569177bc4be17c34b7f83` | Confirmado; agora é o default do perfil nativo |
| Anti-deadzone geral | 0% | Mesmo `Reset` | Confirmado |
| Zona máxima geral | 100% | Mesmo `Reset` | Confirmado |
| Saída máxima geral | 100% | Mesmo `Reset` | Confirmado |
| Forçar saída máxima | falso | Mesmo `Reset` | Confirmado |
| Fuzz | 0 | Mesmo `Reset` | Confirmado |
| Escala vertical | 100% | Mesmo `Reset` | Confirmado |
| Tipo de deadzone | valor enum 0; enum declara `Radial` e `Axial` | `StickDeadZoneInfo::Reset` e `DeadZoneType`, evidências `ev_d375e4dfa4327492f04e4c9dc6f9637f511281e8918569177bc4be17c34b7f83`, `ev_041f4d4c687b0a52117fb8580446c00941941028399fef6bc1a74ded66105c80` | Valor IL confirmado; associação numérica confirmada pela ordem/declaração do enum, sem valor de constante exposto pelo leitor |
| Deadzone por eixo | 10% | `AxisDeadZoneInfo::Reset`, token `0x060019b4`, RVA `0x9314a`, evidência `ev_553b267d1e1a7ef0722186d30f8e40a161066a7d7e3da1159791d8fb42926ad2` | Confirmado; reservado ao modo axial e ainda não exposto no app |
| Anti-deadzone por eixo | 20% | Mesmo `AxisDeadZoneInfo::Reset` | Confirmado; reservado ao modo axial e ainda não exposto no app |
| Zona/saída máximas por eixo | 100% / 100% | Mesmo `AxisDeadZoneInfo::Reset` | Confirmado |
| Limiar de vínculo externo | 75% | `StickDeadZoneInfo::Reset` | Confirmado |
| Inversão de vínculo externo | falso | `StickDeadZoneInfo::Reset` | Confirmado |
| Habilitação inicial de opções do dispositivo | verdadeiro | `DS4DeviceOptions::.ctor`, token `0x060000f2`, RVA `0x88c5`, evidência `ev_d375e4dfa4327492f04e4c9dc6f9637f511281e8918569177bc4be17c34b7f83` | Confirmado; não é uma configuração de perfil implementada aqui |

## Regras locais e estimativas

| Grupo | Valor/regra | Origem | Situação |
|---|---|---|---|
| IDs Sony reconhecidos | `054c:05c4`, `09cc`, `0ba0`, `0ce6`, `0df2` | Lista HID em `src/controller.rs` | Estimado; cobertura precisa de controle físico |
| Centro e escala de stick | centro 127,5; escala por 127,5 até ±1 | Parser de relatórios DS4/DualSense em `src/controller.rs` | Estimado; offsets e amostras Bluetooth não validados |
| Sensibilidade inicial | 1,0× | Default do perfil em `src/profile.rs` | Estimado; o default correspondente do original não foi recuperado |
| Curva inicial | expoente 1,0 | Default e `magnitude.powf(curve)` em `src/profile.rs` | Estimado; não é equivalente à curva Bézier do original |
| Preset original `EnhancedPrecision_91` | para `x=input/axisMax`: `y=0,55x` se `x≤0,4`; `y=x−0,18` se `0,4<x≤0,75`; `y=1,72x−0,72` se `x>0,75`; gravado em LUT com espelhamento para eixo central | `BezierCurve::InitEnhancedPrecision_91`, token `0x0600006c`, RVA `0x31c4`, IL na evidência `ev_d375e4dfa4327492f04e4c9dc6f9637f511281e8918569177bc4be17c34b7f83` | Fórmula do preset confirmada; não há prova de que ele seja o preset padrão |
| Curva Bézier geral | LUT e parâmetros de Newton/subdivisão; curva configurável por quatro pontos de controle | campos e métodos de `DS4Windows.BezierCurve`, evidência `ev_d375e4dfa4327492f04e4c9dc6f9637f511281e8918569177bc4be17c34b7f83` | Estrutura confirmada; seleção do preset padrão e pontos usados pelo perfil padrão ainda desconhecidos |
| Fórmula radial local | se `r <= deadzone`, saída zero; senão `((r-deadzone)/(1-deadzone))^curve * sensitivity`, limitada a 1 e aplicada radialmente | `apply_stick` em `src/profile.rs` | Estimativa local; o IL consultado confirma defaults/configuração, não esta fórmula do original |
| Deadzone configurável no app | 0–40% | Limites da interface local | Escolha de implementação |
| Sensibilidade configurável | 0,2–2,0× | Limites da interface local | Escolha de implementação |
| Expoente de curva configurável | 0,5–2,5 | Limites da interface local | Escolha de implementação |
| Gatilhos | 0–255 mapeado para 0–1 e reenviado em ABS_Z/ABS_RZ | Parser e dispositivo virtual | Estimado; offset varia por transporte/modelo |
| Eixos virtuais | sticks −32768–32767; hat −1–1; gatilhos 0–255 | Configuração `uinput` em `src/virtual_pad.rs` | `uinput` criado no host de teste; Steam/jogos não testados |
| Botões virtuais | códigos Linux `BTN_*`; Cross → BTN_SOUTH, Circle → BTN_EAST | Tabela `target_button` em `src/virtual_pad.rs` | Implementado; mapeamento Steam/jogos não testado |
| Entrada original recuperada por IL | threads separados `ds4Input`/`ds4Output`; leitura síncrona via `HidDevice.ReadFile`; sincronização com `ManualResetEventSlim`; latência por `Stopwatch` | `DS4Device::performDs4Input`, RVA `0x3c7a4`, token `0x060005ac`, evidência `ev_b4eb69fff85a28cc3051ade7df085b90e74beb6cdcfab43015fadd165d031a0a`; `TimeoutTestThread`, RVA `0x3c1e1`, token `0x060005a5` | Confirmado; não há Sleep fixo no loop de leitura de entrada |
| Debounce original | o método `performDs4Input` cria `DS4Control.Debouncer` para os estados de botão usando `Global.DebouncingMs` por controle | `DS4Device::performDs4Input`, token `0x060005ac`; `Global::get_DebouncingMs`, evidência gerenciada atual | Implementado no original; o valor default não foi recuperado desta exportação de assembly |
| Timeout de saída original | loop de teste aguarda 3000 ms antes de enviar novamente o relatório de saída | `DS4Device::TimeoutTestThread`, IL `ldc.i4 3000`, `Thread.Sleep(3000)`, evidência `ev_b4eb69fff85a28cc3051ade7df085b90e74beb6cdcfab43015fadd165d031a0a` | Confirmado para detecção de timeout de saída, não é debounce do botão |
| Polling HID Linux corrigido | timeout 1 ms; enumeração 1,2 s; ciclo ocioso 1 ms; repaint da UI 8 ms | `src/controller.rs` e `src/ui.rs` | Implementado; latência física de hardware ainda não medida |
| Captura de tela | 120 frames antes do PNG | `ControlApp::update` | Implementado |
| Autoteste | 2 segundos de amostras sintéticas | `ControlApp::update` | Implementado; não valida todos os dados de controle |

## Diferenças e lacunas

A configuração do original distingue deadzone radial/axial e mantém valores gerais separados dos valores por eixo. O perfil nativo usa o default radial geral confirmado de 0%; os valores axiais de 10%/20% estão documentados, mas ainda não são aplicados porque o app não oferece seleção do modo axial. A curva exponencial atual é uma aproximação editável, não a curva Bézier original. O leitor integrado recuperou IL; o comando ILSpy falhou porque `ilspycmd` não está instalado, então não foi possível gerar C# decompilado.

O autoteste anterior recebeu relatórios de um Sony HID no host Linux, mas não identificou modelo/transporte nem validou todos os offsets. O parser atual é experimental; os offsets de Bluetooth/sensores devem ser conferidos com hardware antes de uso para jogos. A compatibilidade com Steam/jogos também permanece sem validação real.

## Saída HID de rumble e barra de luz

O IL gerenciado de `DS4Windows.DS4Device::PrepareOutputReportInner(ref bool, ref bool)` (`DS4Windows.dll`, token `0x060005ae`, RVA `0x3db54`, evidência `ev_bfb546c308a13677c12e6c3cab008331ebec9c68c4a804cdfec862c01efa1cf9`) confirma a montagem dos relatórios. No ramo de saída USB, o buffer recebe ID `0x05` no byte 0, `outputFeaturesByte` no byte 1, `0x04` no byte 2, motor pequeno (`RumbleMotorStrengthRightLightFast`) no byte 4, motor grande (`RumbleMotorStrengthLeftHeavySlow`) no byte 5, RGB nos bytes 6–8 e durações de flash nos bytes 9–10. O byte 1 é o campo `outputFeaturesByte`; seu valor numérico não foi estabelecido por esta leitura e permanece estimado como `0x07` no build local. O byte 3 fica reservado/zero nesse ramo.

O ramo `conType == 0` usa layout de relatório Bluetooth: report type no byte 0, `0xC0 | btPollRate` no byte 1, `outputFeaturesByte` no byte 3, `0x04` no byte 4, motores nos bytes 6–7, RGB nos bytes 8–10 e CRC32 no final do payload. `sendOutputReport(bool,bool,bool)` (token `0x060005af`, RVA `0x3de58`) chama `PrepareOutputReportInner`, grava pelo caminho `writeOutput` (`0x060005a5`) e trata falha/encerramento. `setRumble(byte rightLightFastMotor, byte leftHeavySlowMotor)` (token `0x060005b4`, RVA `0x3e340`) copia bytes aos dois motores e marca o estado de saída como alterado; o caminho de rumble automático também pode zerar ambos após `rumbleAutostopTime`. Esses métodos transportam bytes; não foi encontrado nesses corpos um cálculo de intensidade percentual.

O código Linux agora usa o layout USB confirmado: relatório de 32 bytes com cabeçalho `05 07 04 00`, intensidade pequena/grande nos bytes 4/5 e RGB nos bytes 6–8. A intensidade local continua sendo `round(clamp(master,0,1) * clamp(motor_scale,0,1) * 255)` e valores não finitos viram zero; isso é uma conversão de perfil local, não fórmula atribuída ao original. As durações de flash não são configuráveis no perfil e ficam zero. A parada envia o relatório local exato `05 07 04 00 00 00 R G B` seguido de 23 bytes zero (32 bytes no total), preservando o RGB e zerando os motores nos offsets 4/5. O `0x07` continua estimado, pois o valor numérico original de `outputFeaturesByte` não foi recuperado. A saída Bluetooth permanece não implementada.

A rotina de montagem foi lida como IL pela ferramenta gerenciada integrada; C# via ILSpy não foi obtido porque `ilspycmd` não está instalado. Os campos e offsets acima são confirmados estaticamente, mas não foram verificados com hardware nesta etapa. O campo `outputFeaturesByte=0x07`, a conversão percentual local e a operação física dos relatórios continuam sem validação em controle real.

## Modo Rainbow local

A leitura nativa do executável principal confirma que ele é um apphost .NET, não o código de controle: `FUN_14000f330` (VA `0x14000f330`) lê/valida o nome `DS4Windows.dll` em `0x140024180` e emite diagnóstico; `FUN_1400101a0` encaminha a execução para o host .NET 8.0.23; `FUN_14001192c` faz a inicialização CRT e chama a função de entrada. Evidências Ghidra: `ev_8e64e5f1e8c188f758b5c59cf065e82fac4aac3d904e016d2529599cb331d617`, `ev_db56784b303e5a9303256778b1025b07e20ad8b2b53e24c4e28185b113965d72`, `ev_dd6583ceb9d9c6003fcd744498062eedc40f4bca577925f838388d420c3519a2`; a busca encontra `DS4Windows.dll` referido por `0x14000f358` (`ev_80b6cbf4596193ae742bbcc046bd6c45af16ed4ca74fb172b8b225a80ae4e279`). Esses corpos nativos não contêm o protocolo da barra de luz.

Na assembly `DS4Windows.dll` 3.5.0.0, o método gerenciado `DS4Windows.DS4Device::PrepareOutputReportInner(ref bool, ref bool)` (token `0x060005ae`, RVA IL `0x3db54`) define as posições RGB USB em 6–8; o método é parte da listagem IL de `DS4Device` (`ev_4a95ac9cab57d84ebdf37c3e571d89f7c15a6776e56169cbc23d09363776c445`). As buscas textuais por “Rainbow” não retornaram correspondências no `.exe` nem na `.dll` (`ev_4c09e1ac372e019351f094bfce3f5ac20b45fae416edc33269d7f5837e6cb600`, `ev_6935f3049155219197696a76a8826204e863252a0cd81ee53bc75e032d3ea36a`); como a ferramenta pesquisa strings armazenadas, isto não prova ausência absoluta de funcionalidade. Nenhuma regra de animação Rainbow do original foi estabelecida.

Consequentemente, os números abaixo são decisões locais estimadas, não valores atribuídos ao DS4Windows. `RainbowAnimation::advance` usa `hue = (hue + max(dt,0) * clamp(speed,0.02,1.0) * 360) mod 360`, com velocidade em ciclos por segundo, valor inicial `0.15` ciclos/s, matiz de `0°..360°`, saturação e valor HSV fixos em `1.0`; `hsv_to_rgb` converte por setores de `60°`. O quadro é atualizado na cadência UI de 8 ms; o perfil ativo recebe a cor gerada, o pipeline USB preexistente mantém RGB nos bytes 6–8 e já evita escrever relatório idêntico. Desligar o modo, detectar desconexão ou encerrar o app interrompe a animação e recupera a cor manual. Implementação local: `src/ui.rs` (`RainbowAnimation::advance`, `hsv_to_rgb`, `ControlApp::update`) e `src/controller.rs` (`ds4_usb_output_report`). Estes valores e a fórmula estão marcados como estimados em `mechanics.json`; a cor e a animação não foram validadas fisicamente.
