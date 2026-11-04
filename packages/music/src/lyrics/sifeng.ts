export const sifengStylePresets = [
  {
    id: "transparent",
    label: "通透版",
    hint: "明亮、快速的电子流行翻唱 · 听完感觉人生都通透了",
    tags: "Happy Hardcore, Nightcore, J-core influence, Mandopop remix, ultra fast, kawaii high-pitched female voice, anime style vocals, bright synthesizers, rave party, 165 BPM, upbeat, cheerful",
    sampleTitle: "晨雾未散",
    sampleLyrics: "[主歌]\n晨雾还停在窗外\n风轻轻翻过云海\n把昨日收进口袋\n等一束光慢慢来\n\n[副歌]\n你说山河总有回响\n我把心事交给月亮\n若有清风经过身旁\n那是我未说完的向往",
  },
  {
    id: "sifeng",
    label: "司凤版",
    hint: "高能量男声、即兴与重拍舞曲 · 又好听又难听",
    tags: "Chinese bounce, club EDM remix, energetic, fast tempo, heavy bass, four on the floor beat, upbeat dance pop, Four-on-the-floor Drum Beat, Powerful Raspy Male Tenor, Vocal Growls, Gospel Grit, Scat Singing, High Energy",
    sampleTitle: "风经过山海",
    sampleLyrics: "[主歌]\n风经过青色的山\n把晚霞轻轻吹散\n谁在遥远的彼岸\n等一场温柔归还\n\n[副歌]\n月色落在你肩上\n像未寄出的旧篇章\n穿过人海与时光\n我仍记得你的模样",
  },
  {
    id: "transparent-power",
    label: "通透大力版",
    hint: "更强的鼓点、Eurodance 与高音人声 · 这鼓有力气",
    tags: "Eurodance, sped-up C-pop DJ remix with a radio-effect intro and bright Y2K club mix; heavy four-on-the-floor kick, upfront drums, bouncy bassline, euphoric synth leads; driving 160 BPM; high-pitched cute chipmunk-like female vocals in powerful full-voice belts, dry and upfront in the mix.",
    sampleTitle: "光落在远方",
    sampleLyrics: "[主歌]\n风把云吹向远方\n我追着心中的光\n\n[副歌]\n让每个声音明亮\n一起走向新的地方",
  },
  {
    id: "sunken-dj",
    label: "下沉DJ",
    hint: "重低音、Melbourne Bounce 与 Hard Dance · 重低音，弹跳舞曲",
    tags: "heavy four-on-the-floor kick drum, punchy off-beat bouncy bassline, crisp hi-hats, Hard Dance, Melbourne Bounce, 140 BPM, aggressive distorted kick drum, extreme pumping sidechain bass, off-beat donk bass, heavy sub-bass, club banger, relentless rhythm.",
    sampleTitle: "夜色回响",
    sampleLyrics: "[主歌]\n霓虹穿过夜的街角\n心跳随着重拍奔跑\n\n[副歌]\n让低音把黑夜点亮\n一直跳到天明破晓",
  },
] as const;

export type SifengStyleId = (typeof sifengStylePresets)[number]["id"];
