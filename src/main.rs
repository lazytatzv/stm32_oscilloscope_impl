#![no_std]
#![no_main]

use panic_halt as _;
use cortex_m_rt::entry;
use stm32f7xx_hal::{
    pac::{self, interrupt},
    prelude::*,
    serial::{self, Serial},
};
use embedded_hal::serial::{Read, Write};
use cortex_m::peripheral::DWT;

static mut ADC_BUFFER: [u16; 2048] = [0; 2048];
static mut CURRENT_RATE_IDX: usize = 3; // デフォルト 100kHz (RATES[3])
static mut TRIG_LEVEL: u16 = 2048; // デフォルト 2048
static mut RX_BUF: [u8; 16] = [0; 16];
static mut RX_LEN: usize = 0;
static mut SINE_IDX: usize = 0;

const RATES: [u32; 8] = [10_000, 20_000, 50_000, 100_000, 200_000, 500_000, 1_000_000, 2_000_000];

// サイン波テーブル（12ビット解像度：0〜4095、64サンプル）
const SINE_TABLE: [u16; 64] = [
    2048, 2248, 2447, 2642, 2831, 3012, 3185, 3346,
    3495, 3630, 3750, 3853, 3939, 4007, 4056, 4085,
    4095, 4085, 4056, 4007, 3939, 3853, 3750, 3630,
    3495, 3346, 3185, 3012, 2831, 2642, 2447, 2248,
    2048, 1847, 1648, 1453, 1264, 1083,  910,  749,
     600,  465,  345,  242,  156,   88,   39,   10,
       0,   10,   39,   88,  156,  242,  345,  465,
     600,  749,  910, 1083, 1264, 1453, 1648, 1847
];

fn get_arr_for_rate(tim_clk: u32, rate_hz: u32) -> u32 {
    (tim_clk / rate_hz).saturating_sub(1)
}

#[entry]
fn main() -> ! {
    let dp = pac::Peripherals::take().unwrap();
    let mut cp = cortex_m::Peripherals::take().unwrap();

    // DWTサイクルカウンタを有効化
    cp.DWT.enable_cycle_counter();

    // クロック初期化 (216MHz)
    let rcc = dp.RCC.constrain();
    let clocks = rcc.cfgr
        .sysclk(216.MHz())
        .hclk(216.MHz())
        .pclk1(54.MHz())
        .pclk2(108.MHz())
        .freeze();

    // GPIOポート初期化
    let gpioa = dp.GPIOA.split();
    let gpiod = dp.GPIOD.split();

    // アナログピン設定 (PA3 = ADC1_IN3, PA4 = DAC1_OUT1)
    let _adc_pin = gpioa.pa3.into_analog();
    let _dac_pin = gpioa.pa4.into_analog();

    // USART3ピン設定
    let tx = gpiod.pd8.into_alternate();
    let rx = gpiod.pd9.into_alternate();

    // シリアルポート設定 (921600 bps)
    let config = stm32f7xx_hal::serial::Config {
        baud_rate: 921_600.bps(),
        ..Default::default()
    };
    let serial = Serial::new(
        dp.USART3,
        (tx, rx),
        &clocks,
        config,
    );
    let (mut tx, mut rx) = serial.split();

    // TIM2はAPB1タイマークロック（通常2倍される）
    let tim_clk = clocks.timclk1().to_Hz();

    // --- RCC の追加設定 ---
    unsafe {
        let rcc_reg = &*pac::RCC::ptr();
        rcc_reg.apb1enr.modify(|_, w| w.tim2en().enabled());
        rcc_reg.ahb1enr.modify(|_, w| w.dma2en().enabled());
        rcc_reg.apb2enr.modify(|_, w| w.adc1en().enabled());
        rcc_reg.apb1enr.modify(|_, w| w.tim6en().enabled().dacen().enabled());
    }

    // --- TIM2 (ADCサンプリングタイマー) 設定 ---
    let initial_arr = get_arr_for_rate(tim_clk, RATES[unsafe { CURRENT_RATE_IDX }]);
    let tim2 = dp.TIM2;
    tim2.psc.write(|w| w.psc().bits(0));
    tim2.arr.write(|w| w.bits(initial_arr));
    tim2.cr2.write(|w| w.mms().update()); // MMS = 010 (Update)
    tim2.cr1.write(|w| w.cen().enabled());

    // --- DMA2 Stream 0 (ADC1) 設定 ---
    let dma2 = dp.DMA2;
    // 一旦停止
    dma2.st[0].cr.modify(|_, w| w.en().disabled());
    while dma2.st[0].cr.read().en().is_enabled() {}

    // クリアフラグ
    dma2.lifcr.write(|w| w
        .ctcif0().clear()
        .chtif0().clear()
        .cteif0().clear()
        .cdmeif0().clear()
        .cfeif0().clear()
    );

    // 周辺アドレス (ADC1_DR = 0x4001204C)
    dma2.st[0].par.write(|w| unsafe { w.bits(0x4001204C) });
    // メモリアドレス (Rust 2024の static mut 制限に対応するため addr_of_mut! を使用)
    let buffer_ptr = unsafe { core::ptr::addr_of_mut!(ADC_BUFFER) as u32 };
    dma2.st[0].m0ar.write(|w| unsafe { w.bits(buffer_ptr) });
    // 転送バッファサイズ
    dma2.st[0].ndtr.write(|w| unsafe { w.bits(2048) });
    // コントロール
    dma2.st[0].cr.write(|w| unsafe { w
        .chsel().bits(0)              // Channel 0 (ADC1)
        .dir().peripheral_to_memory() // P -> M
        .minc().incremented()         // Memory increment
        .pinc().fixed()               // Peripheral fixed
        .msize().bits(1)              // 16-bit
        .psize().bits(1)              // 16-bit
        .circ().enabled()             // Circular mode
        .pl().high()                  // Priority high
        .en().enabled()               // Enable
    });

    // --- ADC1 設定 ---
    let adc1 = dp.ADC1;
    adc1.cr2.modify(|_, w| w.adon().disabled());
    adc1.cr1.modify(|_, w| w.scan().enabled());
    adc1.cr2.modify(|_, w| unsafe { w
        .dds().set_bit()       // DMA continuous
        .dma().set_bit()       // Enable DMA
        .exten().rising_edge() // Trigger on rising edge
        .extsel().bits(0b0110) // TIM2_TRGO
    });
    adc1.sqr1.modify(|_, w| w.l().bits(0)); // 1 conversion
    adc1.sqr3.modify(|_, w| unsafe { w.sq1().bits(3) }); // Channel 3 (PA3)
    adc1.smpr2.modify(|_, w| w.smp3().bits(0b011)); // 56 cycles
    adc1.cr2.modify(|_, w| w.adon().enabled());

    // --- DAC1 & TIM6 (サイン波出力) 設定 ---
    let dac = dp.DAC;
    dac.cr.modify(|_, w| w.en1().enabled());

    // 1kHz Sine with 64 samples => 64kHz TIM6 frequency
    let dac_arr = (tim_clk / 64_000) - 1;
    let tim6 = dp.TIM6;
    tim6.psc.write(|w| w.psc().bits(0));
    tim6.arr.write(|w| unsafe { w.bits(dac_arr) });
    tim6.dier.write(|w| w.uie().enabled()); // Update interrupt enable

    // NVICでTIM6_DAC割り込みを有効化
    unsafe {
        cortex_m::peripheral::NVIC::unmask(pac::Interrupt::TIM6_DAC);
    }
    tim6.cr1.write(|w| w.cen().enabled());

    let mut last_send = DWT::cycle_count();
    let send_interval_cycles = 216_000_000 / 30; // ~30ms (33fps)

    loop {
        // --- 1. シリアル受信ポーリングとコマンド解析 ---
        let rx_result: Result<u8, _> = rx.read();
        match rx_result {
            Ok(b) => {
                if b == b'\n' || b == b'\r' {
                    if unsafe { RX_LEN } > 0 {
                        let buf = unsafe { &RX_BUF[..RX_LEN] };
                        if buf[0] == b'f' && buf.len() >= 2 {
                            let idx = (buf[1] - b'0') as usize;
                            if idx < 8 {
                                let rate = RATES[idx];
                                let arr = get_arr_for_rate(tim_clk, rate);
                                unsafe {
                                    let tim2_reg = &*pac::TIM2::ptr();
                                    tim2_reg.arr.write(|w| w.bits(arr));
                                    tim2_reg.egr.write(|w| w.ug().set_bit());
                                    CURRENT_RATE_IDX = idx;
                                }
                            }
                        } else if buf[0] == b't' && buf.len() >= 2 {
                            let mut val = 0u16;
                            let mut valid = true;
                            for &digit in &buf[1..] {
                                if digit >= b'0' && digit <= b'9' {
                                    val = val * 10 + (digit - b'0') as u16;
                                } else {
                                    valid = false;
                                    break;
                                }
                            }
                            if valid && val <= 4095 {
                                unsafe {
                                    TRIG_LEVEL = val;
                                }
                            }
                        }
                        unsafe { RX_LEN = 0; }
                    }
                } else {
                    unsafe {
                        if RX_LEN < 16 {
                            RX_BUF[RX_LEN] = b;
                            RX_LEN += 1;
                        } else {
                            RX_LEN = 0;
                        }
                    }
                }
            }
            Err(nb::Error::WouldBlock) => {}
            Err(_) => {
                // エラー時はバッファクリア
                unsafe { RX_LEN = 0; }
            }
        }

        // --- 2. データ送信処理 ---
        let now = DWT::cycle_count();
        if now.wrapping_sub(last_send) >= send_interval_cycles {
            last_send = now;

            // DMA書き込みポインタの取得
            let ndtr = unsafe { (*pac::DMA2::ptr()).st[0].ndtr.read().ndt().bits() as usize };
            let write_ptr = 2048 - ndtr;

            // ローカルバッファに時系列順にコピー (Rust 2024の制限回避のため raw pointer を使用)
            let mut local_buf = [0u16; 2048];
            let buf_ptr = unsafe { core::ptr::addr_of!(ADC_BUFFER) as *const u16 };
            for i in 0..2048 {
                local_buf[i] = unsafe { *buf_ptr.add((write_ptr + i) % 2048) };
            }

            // トリガー条件判定
            let t_level = unsafe { TRIG_LEVEL };
            let mut trig_idx = None;
            // プリトリガー128サンプル、ポストトリガー384サンプル分の空きを確保するため
            // 128 から 2048-384 まででトリガーを探す
            for i in 128..(2048 - 384) {
                if local_buf[i] < t_level && local_buf[i + 1] >= t_level {
                    trig_idx = Some(i);
                    break;
                }
            }

            let mut send_buf = [0u16; 512];
            let actual_trig_pos;
            if let Some(idx) = trig_idx {
                actual_trig_pos = 128u16;
                for j in 0..512 {
                    send_buf[j] = local_buf[idx - 128 + j];
                }
            } else {
                // トリガー未検出時は最新 of 512 サンプル
                actual_trig_pos = 0u16;
                for j in 0..512 {
                    send_buf[j] = local_buf[2048 - 512 + j];
                }
            }

            // --- パケット送信 ---
            let rate = RATES[unsafe { CURRENT_RATE_IDX }];
            let mut checksum = 0u8;

            let send_byte = |b: u8, cs: &mut u8, tx_pin: &mut serial::Tx<pac::USART3>| {
                let _ = nb::block!(tx_pin.write(b));
                *cs = cs.wrapping_add(b);
            };

            // マジックワード (非チェックサム対象)
            let _ = nb::block!(tx.write(0x55));
            let _ = nb::block!(tx.write(0xAA));

            // タイプ (0x01)
            send_byte(0x01, &mut checksum, &mut tx);

            // データサイズ (1024バイト) -> Little Endian
            send_byte(0x00, &mut checksum, &mut tx);
            send_byte(0x04, &mut checksum, &mut tx);

            // サンプリング周波数 (4バイト) -> Little Endian
            send_byte((rate & 0xFF) as u8, &mut checksum, &mut tx);
            send_byte(((rate >> 8) & 0xFF) as u8, &mut checksum, &mut tx);
            send_byte(((rate >> 16) & 0xFF) as u8, &mut checksum, &mut tx);
            send_byte(((rate >> 24) & 0xFF) as u8, &mut checksum, &mut tx);

            // トリガー位置 (2バイト) -> Little Endian
            send_byte((actual_trig_pos & 0xFF) as u8, &mut checksum, &mut tx);
            send_byte(((actual_trig_pos >> 8) & 0xFF) as u8, &mut checksum, &mut tx);

            // 波形データ (512サンプル * 2バイト)
            for j in 0..512 {
                let val = send_buf[j];
                send_byte((val & 0xFF) as u8, &mut checksum, &mut tx);
                send_byte(((val >> 8) & 0xFF) as u8, &mut checksum, &mut tx);
            }

            // チェックサム
            let _ = nb::block!(tx.write(checksum));
        }
    }
}

#[interrupt]
fn TIM6_DAC() {
    unsafe {
        let tim6 = &*pac::TIM6::ptr();
        tim6.sr.modify(|_, w| w.uif().clear());

        let dac = &*pac::DAC::ptr();
        let val = SINE_TABLE[SINE_IDX];
        dac.dhr12r1.write(|w| w.bits(val as u32));
        SINE_IDX = (SINE_IDX + 1) % 64;
    }
}
