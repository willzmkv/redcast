<p align="center">
  <img src="data/icons/dev.willzmkv.RedCast.svg" width="110" alt="RedCast">
</p>

<h1 align="center">RedCast</h1>

<p align="center">
  Efeitos de câmera para <strong>GPUs AMD</strong> (e qualquer GPU DirectX 12): desfoque, troca e remoção de fundo,
  desfoque de lente com profundidade, correção de lente, câmera de celular. Nativo, local, sem nuvem.
</p>

<p align="center"><a href="README.md">English</a> · <a href="docs/rust/GETTING_STARTED.md">Como começar</a> · <a href="docs/rust/STATE.md">Estado</a> · <a href="docs/rust/ROADMAP.md">Roadmap</a> · <a href="AGENTS.md">Guia para agentes de IA</a></p>

> [!IMPORTANT]
> **O RedCast é um derivado do [NV Broadcast](https://github.com/Hkshoonya/nvidia-broadcast-linux)**, criado por
> **DocZeus** ([@Hkshoonya](https://github.com/Hkshoonya)), licença GPL-3.0-ou-posterior. Este repositório nasceu como fork dele e ainda
> contém o aplicativo em Python (`src/nvbroadcast/`). O repositório canônico é o do projeto original. O `LICENSE` (com a exigência de
> atribuição), o `NOTICE` e o `CONTRIBUTORS.md` originais foram mantidos. O README do projeto original está em
> [`docs/upstream/NV_BROADCAST_README.md`](docs/upstream/NV_BROADCAST_README.md). O RedCast **não** é afiliado nem endossado
> pela NVIDIA; NVIDIA, NVIDIA Broadcast, CUDA, TensorRT e Maxine são marcas da NVIDIA Corporation.

## O que é

O NVIDIA Broadcast é ótimo, mas exige uma placa NVIDIA RTX. O RedCast busca o mesmo resultado em hardware **AMD**. No Windows é um
aplicativo **100% nativo em Rust**: sem Python, sem WSL, sem ROCm, sem CUDA. Tudo roda no seu PC; nenhum quadro da câmera sai dele.

## O que funciona hoje (Windows 11, medido numa RX 7700 XT com uma Logitech C922)

* Câmera USB (Media Foundation), 28 a 32 fps em 1280×720 quando a câmera entrega.
* **Câmera de celular** por endereço `http://` de motion JPEG (DroidCam, IP Webcam); o endereço é salvo criptografado. RTSP ainda não.
  *Ainda não testado com um app de celular de verdade.*
* **Fundo:** desfoque (**Soft** uniforme ou **Lens**, que cresce com a distância, com bokeh em disco), trocar por imagem, remover (tela verde).
  Intensidade, escurecer, dessaturar e suavidade da borda.
* **Modelos:** RVM (Ultra, Quality, Balanced, Fast, Auto), MODNet, IS-Net. O RVM é o recomendado: foi o melhor nos quadros avaliados.
* Cor da borda vinda da própria rede (sem franja clara), correção de lente (distorção, zoom, vinheta, nitidez), espelhar, grade.

* **Saída para o OBS:** um endereço local para uma fonte Navegador; a câmera virtual do próprio OBS leva a imagem ao Zoom, Meet ou Teams. Testado com o OBS 33.
* **Comparar** com a imagem original na prévia. A prévia continua ao parar a transmissão.

## O que falta (aparece como SOON no aplicativo)

**Câmera virtual** (para os aplicativos enxergarem a "RedCast Camera" sem passar pelo OBS),
**Auto-frame**, **Eye contact**, **Relight**, **Beauty**, aba de **Áudio**, gravação e o motor para Linux. O plano de cada item, com a
abordagem e o risco, está no [**roadmap**](docs/rust/ROADMAP.md) (em inglês).

## Começar

Requisitos: Windows 11, GPU DirectX 12, câmera, [Rust](https://rustup.rs) 1.88 ou mais novo e o Visual Studio Build Tools (carga C++).

```powershell
git clone https://github.com/willzmkv/redcast
cd redcast\rust
cargo build --release --workspace
.\target\release\redcastd.exe                  # o motor, em 127.0.0.1:43117
.\target\release\redcast-ui.exe --engine       # a janela
```

Na primeira execução os modelos (cerca de 120 MB) são baixados com verificação de SHA-256. Detalhes, opções, arquivos e problemas
comuns: [`docs/rust/GETTING_STARTED.md`](docs/rust/GETTING_STARTED.md).

## Documentação

[Como começar](docs/rust/GETTING_STARTED.md) · [Estado](docs/rust/STATE.md) · [Roadmap](docs/rust/ROADMAP.md) ·
[Modelos](docs/rust/MODELS.md) · [Decisões](docs/rust/DECISIONS.md) · [Validação](docs/rust/VALIDATION.md) ·
[Arquitetura](docs/rust/ARCHITECTURE.md) · [API](docs/rust/API.md) · [Privacidade e segurança](SECURITY.md) · [Guia para agentes](AGENTS.md)

A documentação técnica está em inglês; este arquivo é um resumo.

## Licença

GPL-3.0-ou-posterior ([`LICENSE`](LICENSE)). O código Rust é © willzmkv; o aplicativo Python é © DocZeus e colaboradores, sob a mesma
licença. Os pesos das redes neurais **não** estão no repositório: são baixados dos autores e mantêm suas próprias licenças
([`MODELS.md`](docs/rust/MODELS.md)).
