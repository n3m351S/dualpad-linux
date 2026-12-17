# DualPad Linux

Aplicativo nativo para Linux, desenvolvido em Rust, para monitoramento e configuração de controles Sony DualShock 4 e DualSense.

## Recursos

- Detecção de controles Sony via HID.
- Reconhecimento de joysticks genéricos (copycat).
- Perfis JSON com ajustes e mapeamentos.
- Configuração de analógicos, zonas mortas, sensibilidade e curvas.
- Personalização da barra de luz, incluindo efeitos RGB.
- Controle de vibração.
- Gamepad virtual Linux via `uinput`.
- Interface em português brasileiro, inglês e espanhol.
- Ícone e integração com a bandeja do sistema.
- Minimização para a bandeja e opção de fechar mantendo o aplicativo ativo.
- Inicialização automática com o sistema.

## Estado de validação

- DualShock 4 via USB: detecção e comunicação testadas.
- Iluminação, vibração e efeitos Rainbow: funcionamento confirmado.
- Gamepad virtual: criação confirmada no host de teste.
- Bandeja do sistema: funcionamento corrigido e testado.
- Steam e compatibilidade com jogos: ainda não validadas.
- DualSense físico: ainda não validado.
- Bluetooth e sensores: validação pendente.

## Executar

```sh
cargo run
```

## Instalação por usuário

```sh
sh install.sh
```

A instalação utiliza `~/.local`, sem exigir privilégios de administrador. Dependendo da distribuição, podem ser necessárias permissões udev e acesso a `/dev/uinput`.

## Créditos

Desenvolvido por N3m3515.

Projeto independente. Não inclui binários ou recursos originais do DS4Windows.
