-- 版 4: 個人番号（マイナンバー）の保存。版 3 では保存していなかった。
-- 数字 12 桁、未入力は NULL。検査用数字はアプリで確認する（src/payroll.rs の parse_my_number）

-- 受給者。給与データを削除すると一緒に消える
ALTER TABLE wage_records ADD COLUMN my_number TEXT;

-- 支払者（発行者本人）。どの給与データでも同じ番号を使う
ALTER TABLE profile ADD COLUMN my_number TEXT;
