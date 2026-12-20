//! What Home says when its Home button is tapped again: a greeting and a proverb, both in
//! English or both in Vietnamese, picked at random ("Xin chào · Có công mài sắt, có ngày nên
//! kim."), the greeting the notification's title. A hundred proverbs, fifty in each language.

/// (greeting, proverbs) per language.
const LANGUAGES: &[(&str, &[&str])] = &[
    ("Hello", &[
        "Well begun is half done.",
        "Every day is a new beginning.",
        "The early bird catches the worm.",
        "Knowledge is power.",
        "Slow and steady wins the race.",
        "Practice makes perfect.",
        "A journey of a thousand miles begins with a single step.",
        "Where there's a will, there's a way.",
        "Rome wasn't built in a day.",
        "Little by little, one travels far.",
        "Every cloud has a silver lining.",
        "Tomorrow is another day.",
        "Home is where the heart is.",
        "There's no place like home.",
        "Welcome is the best dish.",
        "A good book is a good friend.",
        "A book is a garden carried in the pocket.",
        "Learning is a treasure that follows its owner everywhere.",
        "It's never too late to learn.",
        "Live and learn.",
        "Better late than never.",
        "Patience is a virtue.",
        "Actions speak louder than words.",
        "Fortune favours the bold.",
        "After rain comes sunshine.",
        "Many hands make light work.",
        "Laughter is the best medicine.",
        "Good things come to those who wait.",
        "Time and tide wait for no man.",
        "The pen is mightier than the sword.",
        "When one door closes, another opens.",
        "Make hay while the sun shines.",
        "Don't judge a book by its cover.",
        "Still waters run deep.",
        "Tall oaks from little acorns grow.",
        "Two heads are better than one.",
        "All's well that ends well.",
        "Variety is the spice of life.",
        "Count your blessings.",
        "Look before you leap.",
        "Nothing ventured, nothing gained.",
        "Haste makes waste.",
        "Silence is golden.",
        "Honesty is the best policy.",
        "The best things in life are free.",
        "A merry heart makes a long life.",
        "One today is worth two tomorrows.",
        "A friend in need is a friend indeed.",
        "Wisdom begins in wonder.",
        "The more you read, the more you know.",
    ]),
    ("Xin chào", &[
        "Lời chào cao hơn mâm cỗ.",
        "Có công mài sắt, có ngày nên kim.",
        "Học, học nữa, học mãi.",
        "Đi một ngày đàng, học một sàng khôn.",
        "Uống nước nhớ nguồn.",
        "Ăn quả nhớ kẻ trồng cây.",
        "Tốt gỗ hơn tốt nước sơn.",
        "Chớ thấy sóng cả mà ngã tay chèo.",
        "Kiến tha lâu cũng đầy tổ.",
        "Một cây làm chẳng nên non, ba cây chụm lại nên hòn núi cao.",
        "Có chí thì nên.",
        "Không thầy đố mày làm nên.",
        "Học thầy không tày học bạn.",
        "Muốn biết phải hỏi, muốn giỏi phải học.",
        "Ăn vóc, học hay.",
        "Một chữ cũng là thầy, nửa chữ cũng là thầy.",
        "Mưa dầm thấm lâu.",
        "Nước chảy đá mòn.",
        "Thua keo này, ta bày keo khác.",
        "Sau cơn mưa trời lại sáng.",
        "Gần mực thì đen, gần đèn thì rạng.",
        "Lá lành đùm lá rách.",
        "Một miếng khi đói bằng một gói khi no.",
        "Tiên học lễ, hậu học văn.",
        "Ngọc không mài không sáng.",
        "Ở hiền gặp lành.",
        "Thương người như thể thương thân.",
        "Năng nhặt chặt bị.",
        "Cái nết đánh chết cái đẹp.",
        "Người ta là hoa đất.",
        "Đói cho sạch, rách cho thơm.",
        "Chọn bạn mà chơi, chọn nơi mà ở.",
        "Lời nói chẳng mất tiền mua, lựa lời mà nói cho vừa lòng nhau.",
        "Tre già măng mọc.",
        "Trăm hay không bằng tay quen.",
        "Học ăn, học nói, học gói, học mở.",
        "Ăn có nhai, nói có nghĩ.",
        "Thất bại là mẹ thành công.",
        "Khéo ăn thì no, khéo co thì ấm.",
        "Mất lòng trước, được lòng sau.",
        "Hữu xạ tự nhiên hương.",
        "Một điều nhịn, chín điều lành.",
        "Đất lành chim đậu.",
        "Có bột mới gột nên hồ.",
        "Vạn sự khởi đầu nan.",
        "Nhập gia tùy tục.",
        "Bán anh em xa, mua láng giềng gần.",
        "Công cha như núi Thái Sơn, nghĩa mẹ như nước trong nguồn chảy ra.",
        "Bầu ơi thương lấy bí cùng, tuy rằng khác giống nhưng chung một giàn.",
        "Ăn chắc mặc bền.",
    ]),
];

/// The message for the random number `r`: "Greeting · proverb" (the card's title, its text).
pub fn pick(r: u64) -> String {
    let (greeting, proverbs) = LANGUAGES[(r % LANGUAGES.len() as u64) as usize];
    let proverb = proverbs[((r >> 32) % proverbs.len() as u64) as usize];
    format!("{} · {}", greeting, proverb)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fifty_proverbs_in_english_and_fifty_in_vietnamese() {
        assert_eq!(LANGUAGES.iter().map(|(g, _)| *g).collect::<Vec<_>>(), ["Hello", "Xin chào"]);
        for (greeting, proverbs) in LANGUAGES {
            assert_eq!(proverbs.len(), 50, "{}", greeting);
            let mut unique = proverbs.to_vec();
            unique.sort();
            unique.dedup();
            assert_eq!(unique.len(), 50, "no proverb twice: {}", greeting);
            // The card takes "Title · rest" apart only for a short title, and shows three lines.
            assert!(greeting.chars().count() <= 24);
            assert!(proverbs.iter().all(|p| p.chars().count() <= 80 && !p.contains(" · ")));
        }
    }

    #[test]
    fn picks_a_greeting_and_a_proverb_of_one_language() {
        for r in [0u64, 1, 7, u64::MAX, 0x1234_5678_9abc_def0] {
            let text = pick(r);
            let (greeting, proverb) = text.split_once(" · ").unwrap();
            let (_, proverbs) = LANGUAGES.iter().find(|(g, _)| *g == greeting).unwrap();
            assert!(proverbs.contains(&proverb));
        }
    }
}
