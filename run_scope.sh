#!/bin/bash
# 🚀 STM32 Oscilloscope Secure Local Server & Auto Launcher
# This script runs a secure local HTTP server and automatically opens the browser.
# Web Serial API requires a Secure Context (like http://localhost) to function.

PORT=8000
HTML_FILE="oscilloscope.html"

# バックグラウンドのPythonサーバーやプロセスのクリーンアップを確実に行うためのトラップ設定
cleanup() {
    echo -e "\n🛑 ローカルサーバー (PID: $SERVER_PID) を停止しています..."
    kill $SERVER_PID 2>/dev/null
    exit 0
}
trap cleanup SIGINT SIGTERM EXIT

echo "=========================================================="
echo "🛡️  Web Serial API Secure Context Launcher"
echo "=========================================================="
echo "💡 Web Serial APIはセキュリティ上、ローカルファイル(file://)では動作しません。"
echo "   動作にはセキュアコンテキスト (http://localhost) が必須です。"
echo "=========================================================="

# Python3 がインストールされているか確認
if ! command -v python3 &> /dev/null; then
    echo "❌ エラー: python3 が見つかりません。サーバーを起動できません。"
    exit 1
fi

# ポートが既に使用されているかチェックし、空いているポートを探す
while lsof -i :$PORT -t &> /dev/null; do
    echo "⚠️  ポート $PORT は使用中です。次のポートを試します..."
    PORT=$((PORT + 1))
done

echo "🟢 http://localhost:$PORT でサーバーを起動中..."

# Pythonの軽量HTTPサーバーをバックグラウンドで起動 (ログは捨てる)
python3 -m http.server $PORT &> /dev/null &
SERVER_PID=$!

# サーバーが立ち上がるのを少し待つ
sleep 1

# プラットフォーム(OS)を判定して適切なブラウザオープンコマンドを実行
URL="http://localhost:$PORT/$HTML_FILE"
echo "🌐 ブラウザでオシロスコープを開いています: $URL"

if [[ "$OSTYPE" == "darwin"* ]]; then
    # macOS
    open "$URL"
elif [[ "$OSTYPE" == "linux-gnu"* ]]; then
    # Linux
    xdg-open "$URL"
elif [[ "$OSTYPE" == "msys" || "$OSTYPE" == "cygwin" || "$OSTYPE" == "win32" ]]; then
    # Windows
    start "$URL"
else
    # フォールバック
    echo "👉 ブラウザで次のURLを手動で開いてください: $URL"
fi

echo "🟢 測定中... 終了するには [Ctrl+C] を押してください。"

# バックグラウンドプロセスが終了するのを待機
wait $SERVER_PID
